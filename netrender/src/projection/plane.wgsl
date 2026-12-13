// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> inverse: mat4x4f;

fn pixel(p: vec2i) -> vec4f {
    if (any(p < vec2i(0)) || any(p >= vec2i(textureDimensions(src)))) {return vec4f(0.0);}
    return textureLoad(src, p, 0);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if (any(id.xy >= textureDimensions(dst))) {return;}
    let local = inverse * vec4f(vec2f(id.xy) + vec2f(0.5), 0.0, 1.0);
    var color = vec4f(0.0);
    if (local.w > 0.0) {
        let uv = local.xy / local.w - vec2f(0.5);
        if (all(uv > vec2f(-1.0)) && all(uv < vec2f(textureDimensions(src)))) {
            let p = vec2i(floor(uv));
            let f = fract(uv);
            color = mix(mix(pixel(p), pixel(p+vec2i(1,0)), f.x),
                        mix(pixel(p+vec2i(0,1)), pixel(p+vec2i(1,1)), f.x), f.y);
        }
    }
    textureStore(dst, vec2i(id.xy), color);
}
