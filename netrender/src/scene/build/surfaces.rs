use super::*;

impl Scene {
    pub fn declare_compositor_surface(&mut self, surface: CompositorSurface) {
        if let Some(existing) = self
            .compositor_surfaces
            .iter_mut()
            .find(|s| s.key == surface.key)
        {
            *existing = surface;
        } else {
            self.compositor_surfaces.push(surface);
        }
    }

    pub fn undeclare_compositor_surface(&mut self, key: SurfaceKey) {
        self.compositor_surfaces.retain(|s| s.key != key);
    }

    pub fn set_surface_transform(&mut self, key: SurfaceKey, transform: [f32; 6]) {
        if let Some(s) = self.compositor_surfaces.iter_mut().find(|s| s.key == key) {
            s.transform = transform;
        }
    }

    pub fn set_surface_clip(&mut self, key: SurfaceKey, clip: Option<[f32; 4]>) {
        if let Some(s) = self.compositor_surfaces.iter_mut().find(|s| s.key == key) {
            s.clip = clip;
        }
    }

    pub fn set_surface_opacity(&mut self, key: SurfaceKey, opacity: f32) {
        if let Some(s) = self.compositor_surfaces.iter_mut().find(|s| s.key == key) {
            s.opacity = opacity;
        }
    }
}
