# Perspective on the element plane

Applies Genet's 2026-12-07 live authoring plan, A7, and refines T1 in its
2026-09-12 CSS 3D plan. Mark chose isolated surfaces across Classic, sparse
GPU and CPU on December 13, allowing a provider change if materially better.
The providers accept affine geometry. Changing the vector path alone would
still leave image brushes, masks and glyphs to fix separately. A projected
surface keeps all three sampling the same coordinates, at the cost of an
intermediate and resampling when magnified. There is no speed comparison.

Genet owns CSS transform accumulation, flattening and depth order. The
paint stream carries its completed column-major matrix. Netrender owns the
z=0 homography, homogeneous viewport clipping at positive w, inverse and
conservative bounds. Isolate consecutive draws in a common plane with a
common device clip. Place the projected image where the draws occurred;
preserve surrounding layers and device clips. Clip shapes follow their own
matrix. Keep affine draws on the ordinary path. Both GPU implementations
use the renderer's device; CPU uses premultiplied pixels. Temporary images
must not replace an application image or survive in retained tiles.

Done when forward and inverse agree through scroll and placement, a horizon
crossing is bounded and a behind-camera plane disappears; projected pixels
for geometry, images and shaped text match the plane rather than the old
affine approximation; clipping, painter order and a subsequent affine frame
remain correct. Check all three renderers and the Genet consumer. This does
not add a 3D depth buffer or change CSS hit/stacking policy.
