override HAS_ROUNDED_CORNERS: bool = true;

override INVERT: bool = false;

struct ClipParams {
    bounds: vec4<f32>,
    radii: vec4<f32>,
}

@group(0) @binding(0)
var<uniform> params: ClipParams;

struct VsOut {
    @builtin(position) position: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let corner = vec2<f32>(
        f32(vi & 1u),
        f32((vi >> 1u) & 1u),
    );
    let pos = vec2<f32>(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0);
    var out: VsOut;
    out.position = vec4<f32>(pos, 0.0, 1.0);
    return out;
}

fn sdRoundedRect(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let p = in.position.xy;
    let center = (params.bounds.xy + params.bounds.zw) * 0.5;
    let half_size = (params.bounds.zw - params.bounds.xy) * 0.5;

    var coverage: f32;
    if (HAS_ROUNDED_CORNERS) {
        let r = clamp(params.radii.x, 0.0, min(half_size.x, half_size.y));
        let d = sdRoundedRect(p - center, half_size, r);
        coverage = clamp(0.5 - d, 0.0, 1.0);
    } else {
        let q = abs(p - center) - half_size;
        let d = max(q.x, q.y);
        coverage = clamp(0.5 - d, 0.0, 1.0);
    }

    let out = select(coverage, 1.0 - coverage, INVERT);
    return vec4<f32>(out, out, out, out);
}
