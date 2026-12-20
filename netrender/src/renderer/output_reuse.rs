use super::Renderer;

impl Renderer {
    pub fn vello_output_reuse_allowed(&self) -> bool {
        #[cfg(not(feature = "classic-vello"))]
        {
            false
        }
        #[cfg(feature = "classic-vello")]
        {
            self.tile_cache.is_some()
                && self
                    .vello_rasterizer
                    .as_ref()
                    .and_then(|rasterizer| rasterizer.try_lock().ok())
                    .is_some_and(|rasterizer| !rasterizer.dirty_overlay_enabled())
        }
    }
}

#[cfg(all(test, feature = "classic-vello"))]
mod tests {
    use crate::{NetrenderOptions, boot, create_netrender_instance};

    #[test]
    fn qualified_output_reuse_requires_classic_without_animated_diagnostics() {
        let handles = boot().expect("wgpu adapter required for reuse-policy control");
        let unavailable = create_netrender_instance(handles.clone(), NetrenderOptions::default())
            .expect("renderer without Classic");
        assert!(!unavailable.vello_output_reuse_allowed());

        let renderer = create_netrender_instance(
            handles,
            NetrenderOptions {
                tile_cache_size: Some(16),
                enable_vello: true,
                ..Default::default()
            },
        )
        .expect("Classic renderer");
        assert!(renderer.vello_output_reuse_allowed());
        {
            let _held = renderer.vello_rasterizer.as_ref().unwrap().lock().unwrap();
            assert!(
                !renderer.vello_output_reuse_allowed(),
                "eligibility never waits on the rasterizer"
            );
        }
        renderer
            .vello_rasterizer
            .as_ref()
            .unwrap()
            .lock()
            .unwrap()
            .set_dirty_overlay(true, 30);
        assert!(!renderer.vello_output_reuse_allowed());
        renderer
            .vello_rasterizer
            .as_ref()
            .unwrap()
            .lock()
            .unwrap()
            .set_dirty_overlay(false, 30);
        assert!(renderer.vello_output_reuse_allowed());
    }
}
