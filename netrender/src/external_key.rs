#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SourceAlpha {
    #[default]
    Straight,
    Premultiplied,
}

pub const EXTERNAL_IMAGE_KEY_BASE: u64 = 0xC000_0000_0000_0000;

pub fn external_image_key(producer_key: u64) -> u64 {
    assert!(
        producer_key < (1_u64 << 62),
        "external producer key {producer_key:#x} exceeds the lower-62-bit namespace"
    );
    EXTERNAL_IMAGE_KEY_BASE | producer_key
}

#[derive(Debug, Clone, Copy)]
pub struct ExternalTexturePlacement {
    pub dest_rect: [f32; 4],
    pub uv: [f32; 4],
    pub opacity: f32,
    pub alpha: SourceAlpha,
}

impl ExternalTexturePlacement {
    pub fn new(dest_rect: [f32; 4]) -> Self {
        Self {
            dest_rect,
            uv: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            alpha: SourceAlpha::Straight,
        }
    }

    pub fn with_uv(mut self, uv: [f32; 4]) -> Self {
        self.uv = uv;
        self
    }

    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    pub fn with_alpha(mut self, alpha: SourceAlpha) -> Self {
        self.alpha = alpha;
        self
    }
}
