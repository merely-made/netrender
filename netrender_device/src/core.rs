pub const REQUIRED_FEATURES: wgpu::Features = wgpu::Features::empty();

pub const REQUIRED_INTER_STAGE_VARIABLES: u32 = 28;

fn raised_for_netrender(mut limits: wgpu::Limits) -> wgpu::Limits {
    limits.max_inter_stage_shader_variables = limits
        .max_inter_stage_shader_variables
        .max(REQUIRED_INTER_STAGE_VARIABLES);
    limits
}

#[derive(Clone, Debug, Default)]
pub struct TenantNeeds {
    pub required_features: wgpu::Features,
    pub optional_features: wgpu::Features,
    pub limits: Option<wgpu::Limits>,
    pub label: Option<&'static str>,
    pub greedy: bool,
    pub apply_limit_buckets: bool,
}

impl TenantNeeds {
    fn features(&self, available: wgpu::Features) -> wgpu::Features {
        let opportunistic = if self.greedy {
            (available - wgpu::Features::MAPPABLE_PRIMARY_BUFFERS)
                & !wgpu::Features::all_experimental_mask()
        } else {
            self.optional_features & available & !wgpu::Features::all_experimental_mask()
        };
        REQUIRED_FEATURES | self.required_features | opportunistic
    }

    fn limits(&self, adapter: &wgpu::Adapter) -> wgpu::Limits {
        if self.greedy {
            raised_for_netrender(adapter.limits())
        } else {
            raised_for_netrender(self.limits.clone().unwrap_or_default())
        }
    }
}

#[derive(Clone)]
pub struct WgpuHandles {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

#[derive(Debug)]
pub enum BootError {
    Adapter(wgpu::RequestAdapterError),
    MissingFeatures(wgpu::Features),
    Device(wgpu::RequestDeviceError),
    ConflictingNeeds(&'static str),
}

impl std::fmt::Display for BootError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Adapter(e) => write!(f, "could not request a wgpu adapter: {e}"),
            Self::MissingFeatures(missing) => {
                write!(f, "adapter is missing required features: {missing:?}")
            }
            Self::Device(e) => write!(f, "device request failed: {e}"),
            Self::ConflictingNeeds(why) => write!(f, "conflicting tenant needs: {why}"),
        }
    }
}

impl std::error::Error for BootError {}

impl From<wgpu::RequestAdapterError> for BootError {
    fn from(e: wgpu::RequestAdapterError) -> Self {
        Self::Adapter(e)
    }
}

impl From<wgpu::RequestDeviceError> for BootError {
    fn from(e: wgpu::RequestDeviceError) -> Self {
        Self::Device(e)
    }
}

pub async fn boot_async() -> Result<WgpuHandles, BootError> {
    boot_async_with(default_backends()).await
}

fn default_backends() -> wgpu::Backends {
    wgpu::Backends::from_env().unwrap_or_else(wgpu::Backends::all)
}

pub async fn boot_async_with(backends: wgpu::Backends) -> Result<WgpuHandles, BootError> {
    boot_async_shared(backends, None, &TenantNeeds::default()).await
}

pub async fn boot_async_shared(
    backends: wgpu::Backends,
    compatible: Option<&wgpu::Surface<'_>>,
    needs: &TenantNeeds,
) -> Result<WgpuHandles, BootError> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        flags: wgpu::InstanceFlags::default(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        backend_options: wgpu::BackendOptions::default(),
        display: None,
    });
    boot_async_on(instance, compatible, needs).await
}

pub async fn boot_async_on(
    instance: wgpu::Instance,
    compatible: Option<&wgpu::Surface<'_>>,
    needs: &TenantNeeds,
) -> Result<WgpuHandles, BootError> {
    if needs.greedy && needs.apply_limit_buckets {
        return Err(BootError::ConflictingNeeds(
            "greedy takes the adapter's full limits and apply_limit_buckets \
             replaces them with wgpu's buckets; a tenant cannot have both",
        ));
    }

    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: compatible,
            force_fallback_adapter: false,
            apply_limit_buckets: needs.apply_limit_buckets,
        })
        .await?;

    let missing = (REQUIRED_FEATURES | needs.required_features) - adapter.features();
    if !missing.is_empty() {
        return Err(BootError::MissingFeatures(missing));
    }

    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some(needs.label.unwrap_or("netrender device")),
            required_features: needs.features(adapter.features()),
            required_limits: needs.limits(&adapter),
            ..Default::default()
        })
        .await?;

    Ok(WgpuHandles {
        instance,
        adapter,
        device,
        queue,
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub fn boot() -> Result<WgpuHandles, BootError> {
    pollster::block_on(boot_async())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn boot_with(backends: wgpu::Backends) -> Result<WgpuHandles, BootError> {
    pollster::block_on(boot_async_with(backends))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn boot_shared(
    backends: wgpu::Backends,
    compatible: Option<&wgpu::Surface<'_>>,
    needs: &TenantNeeds,
) -> Result<WgpuHandles, BootError> {
    pollster::block_on(boot_async_shared(backends, compatible, needs))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn boot_on(
    instance: wgpu::Instance,
    compatible: Option<&wgpu::Surface<'_>>,
    needs: &TenantNeeds,
) -> Result<WgpuHandles, BootError> {
    pollster::block_on(boot_async_on(instance, compatible, needs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_clear_readback_smoke() {
        let dev = boot().expect("wgpu boot");

        let size = wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        };
        let texture = dev.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("S1 smoke target"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = dev
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("S1 smoke encoder"),
            });
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("S1 smoke pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 1.0,
                            g: 0.0,
                            b: 0.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }

        let padded_bytes_per_row = (4 * 4_u32).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = dev.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("S1 smoke readback"),
            size: padded_bytes_per_row as u64 * 4,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: 0, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(4),
                },
            },
            size,
        );
        dev.queue.submit([encoder.finish()]);

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        dev.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("device poll");
        rx.recv()
            .expect("map_async sender dropped")
            .expect("map failed");

        let mapped = slice.get_mapped_range().expect("map range");
        assert_eq!(&mapped[0..4], &[255, 0, 0, 255]);
    }
}
