// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! The one synchronous GPU wait a surface has: copying pixels back.

use super::SurfaceError;
use std::time::Duration;

/// How long a readback waits for the GPU before it fails.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Copy `[x, y, w, h]` of an RGBA8 texture into `out`, tightly packed.
pub(super) fn read(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    [x, y, w, h]: [u32; 4],
    out: &mut [u8],
) -> Result<(), SurfaceError> {
    let row_bytes = w * 4;
    let padded = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("NetRender surface readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    let submission = queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    let failed = |reason: String| SurfaceError::Device(reason);
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(TIMEOUT),
        })
        .map_err(|error| failed(format!("readback poll: {error}")))?;
    rx.recv_timeout(TIMEOUT)
        .map_err(|error| failed(format!("readback callback: {error}")))?
        .map_err(|error| failed(format!("readback map: {error}")))?;
    {
        let mapped = slice
            .get_mapped_range()
            .map_err(|error| failed(format!("readback range: {error}")))?;
        let row = row_bytes as usize;
        for (index, chunk) in out.chunks_exact_mut(row).enumerate() {
            let start = index * padded as usize;
            chunk.copy_from_slice(&mapped[start..start + row]);
        }
    }
    buffer.unmap();
    Ok(())
}
