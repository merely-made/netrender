// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! External-image keys and placements. Plain data that paint translators
//! write into scenes; the same-device composite that reads them is in
//! `external_texture` behind the `wgpu` feature.

/// How a producer texture's alpha is encoded, which selects the blend the
/// composite uses over the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SourceAlpha {
    /// Color is **straight** (non-premultiplied): the composite multiplies RGB
    /// by alpha at blend time (`ALPHA_BLENDING`). The default preserves legacy
    /// callers and is appropriate for straight-alpha targets. Default WebGL
    /// contexts are premultiplied and must pass [`Self::Premultiplied`].
    #[default]
    Straight,
    /// Color is **premultiplied** (RGB already carries alpha): the composite
    /// blends with `PREMULTIPLIED_ALPHA_BLENDING` and scales the whole tuple by
    /// `opacity`. Use for accelerated webview output (WebView2 / CEF OSR /
    /// WKWebView), whose composited surfaces are premultiplied.
    Premultiplied,
}

/// Reserve the upper-quarter image-key range for host-owned, same-device
/// producer images. Paint translators must derive an image key through this
/// helper instead of placing the producer's local key directly in a Scene.
/// Ordinary document image keys remain caller-owned and must not use this
/// range.
pub const EXTERNAL_IMAGE_KEY_BASE: u64 = 0xC000_0000_0000_0000;

/// Stable Scene image key for a host producer key.
///
/// Producer keys occupy the lower 62 bits. Rejecting an out-of-range key is
/// deliberate: masking would silently alias two live producers.
pub fn external_image_key(producer_key: u64) -> u64 {
    assert!(
        producer_key < (1_u64 << 62),
        "external producer key {producer_key:#x} exceeds the lower-62-bit namespace"
    );
    EXTERNAL_IMAGE_KEY_BASE | producer_key
}

/// One external texture draw into a target view.
#[derive(Debug, Clone, Copy)]
pub struct ExternalTexturePlacement {
    /// Destination rectangle in target pixel coordinates.
    pub dest_rect: [f32; 4],
    /// Source UV rectangle in normalized texture coordinates.
    pub uv: [f32; 4],
    /// Additional opacity applied while blending over the target.
    pub opacity: f32,
    /// How the source's alpha is encoded (selects the blend). Defaults to
    /// [`SourceAlpha::Straight`] so existing call sites are unchanged.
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

    /// Set the source alpha convention (default [`SourceAlpha::Straight`]).
    pub fn with_alpha(mut self, alpha: SourceAlpha) -> Self {
        self.alpha = alpha;
        self
    }
}
