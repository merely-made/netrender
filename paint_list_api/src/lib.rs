#![deny(unsafe_code)]

use serde::{Deserialize, Serialize};

pub mod items;
pub mod primitives;
pub mod specs;

mod projection;
pub use projection::PlaneTransform;
pub use items::*;
pub use primitives::*;
pub use specs::*;

pub trait PaintList: Clone + std::fmt::Debug + Serialize + for<'de> Deserialize<'de> {
    fn engine_id(&self) -> EngineId;

    fn viewport(&self) -> DeviceIntSize;

    fn generation_id(&self) -> u64;

    fn commands(&self) -> &[PaintCmd];

    fn fonts(&self) -> &[FontResource] {
        &[]
    }

    fn images(&self) -> &[ImageResource] {
        &[]
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct FontResource {
    pub key: FontInstanceKey,
    pub data: std::sync::Arc<Vec<u8>>,
    pub index: u32,
    pub axes: Vec<([u8; 4], f32)>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ImageResource {
    pub key: ImageKey,
    pub width: u32,
    pub height: u32,
    pub data: std::sync::Arc<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct EngineId(pub u32);

impl EngineId {
    pub const GENET: Self = Self(0);
    pub const NEMATIC: Self = Self(1);
    pub const SCRYING: Self = Self(2);
    pub const INKER: Self = Self(3);
    pub const UNASSIGNED: Self = Self(u32::MAX);
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum PaintCmd {
    PushClip(ClipSpec),
    PopClip,
    PushTransform(TransformSpec),
    PopTransform,
    PushLayer(LayerSpec),
    PopLayer,

    DrawRect(RectItem),
    DrawStroke(StrokeItem),
    DrawLine(LineItem),
    DrawPath(PathItem),
    DrawBorder(BorderItem),
    DrawLinearGradient(LinearGradientItem),
    DrawRadialGradient(RadialGradientItem),
    DrawConicGradient(ConicGradientItem),
    DrawText(TextRunItem),
    DrawImage(ImageItem),
    DrawRepeatingImage(RepeatingImageItem),
    DrawExternalTexture(ExternalTextureItem),
    DrawShadow(ShadowItem),

    PushShadow(ShadowSpec),
    PopAllShadows,

    HitTest(HitTestItem),

    PlaceRetainedFragment(RetainedFragmentRef),

    DrawBackdropBlur(BackdropBlurSpec),
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct BackdropBlurSpec {
    pub bounds: LayoutRect,
    pub radius_px: f32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct RetainedFragmentRef {
    pub id: u64,
    pub origin: LayoutPoint,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaintEnvelope {
    pub engine: EngineId,
    pub viewport: DeviceIntSize,
    pub generation: u64,
    pub commands: Vec<PaintCmd>,
    pub fonts: Vec<FontResource>,
    pub images: Vec<ImageResource>,
}

impl PaintEnvelope {
    pub fn same_content(&self, other: &Self) -> bool {
        let Self {
            engine,
            viewport,
            generation: _,
            commands,
            fonts,
            images,
        } = self;
        engine == &other.engine
            && viewport == &other.viewport
            && commands == &other.commands
            && fonts == &other.fonts
            && images == &other.images
    }

    pub fn from_list<L: PaintList>(list: &L) -> Self {
        Self {
            engine: list.engine_id(),
            viewport: list.viewport(),
            generation: list.generation_id(),
            commands: list.commands().to_vec(),
            fonts: list.fonts().to_vec(),
            images: list.images().to_vec(),
        }
    }
}

impl PaintList for PaintEnvelope {
    fn engine_id(&self) -> EngineId {
        self.engine
    }
    fn viewport(&self) -> DeviceIntSize {
        self.viewport
    }
    fn generation_id(&self) -> u64 {
        self.generation
    }
    fn commands(&self) -> &[PaintCmd] {
        &self.commands
    }
    fn fonts(&self) -> &[FontResource] {
        &self.fonts
    }
    fn images(&self) -> &[ImageResource] {
        &self.images
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct PrimitiveFlags(pub u32);

impl PrimitiveFlags {
    pub const HIT_TESTABLE: Self = Self(1 << 0);
    pub const IS_BACKFACE: Self = Self(1 << 1);
    pub const ANTIALIASED: Self = Self(1 << 2);

    pub const fn empty() -> Self {
        Self(0)
    }

    pub fn contains(&self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
}

impl std::ops::BitOr for PrimitiveFlags {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for PrimitiveFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct CommonPlacement {
    pub bounds: LayoutRect,
    pub flags: PrimitiveFlags,
}

impl CommonPlacement {
    pub fn new(bounds: LayoutRect) -> Self {
        Self {
            bounds,
            flags: PrimitiveFlags::empty(),
        }
    }
}

#[cfg(test)]
mod tests;
