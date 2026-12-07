// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Plain types shared with `netrender`'s scene vocabulary. They need no
//! GPU, so they compile with the `wgpu` feature off.

/// Analytic gradient kind, used by `netrender::SceneGradient` and the
/// vello rasterizer's gradient translator. The numeric values are
/// preserved for any future ABI that might re-introduce a WGSL
/// gradient pipeline; do not renumber.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum GradientKind {
    Linear = 0,
    Radial = 1,
    Conic = 2,
}

impl GradientKind {
    pub fn as_u32(self) -> u32 {
        self as u32
    }
}

/// Stable, consumer-supplied identifier for a compositor surface.
/// Survives across frames; the consumer owns the keyspace and chooses
/// how it maps to its native textures.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SurfaceKey(pub u64);
