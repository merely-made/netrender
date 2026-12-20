use crate::core::WgpuHandles;

pub use crate::types::SurfaceKey;

pub struct LayerPresent {
    pub key: SurfaceKey,
    pub source_rect_in_master: [u32; 4],
    pub world_transform: [f32; 6],
    pub clip: Option<[f32; 4]>,
    pub opacity: f32,
    pub dirty: bool,
}

pub struct PresentedFrame<'a> {
    pub master: &'a wgpu::Texture,
    pub handles: &'a WgpuHandles,
    pub layers: &'a [LayerPresent],
}

pub trait Compositor {
    fn declare_surface(&mut self, key: SurfaceKey, world_bounds: [f32; 4]);

    fn destroy_surface(&mut self, key: SurfaceKey);

    fn present_frame(&mut self, frame: PresentedFrame<'_>);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compositor_is_object_safe() {
        fn _accepts_dyn(_: &mut dyn Compositor) {}
    }

    #[test]
    fn layer_present_constructible_with_literals() {
        let lp = LayerPresent {
            key: SurfaceKey(42),
            source_rect_in_master: [0, 0, 256, 256],
            world_transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            clip: None,
            opacity: 1.0,
            dirty: false,
        };
        assert_eq!(lp.key, SurfaceKey(42));
    }
}
