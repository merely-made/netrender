struct ColorMatrixParams {
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
    row3: vec4<f32>,
    bias: vec4<f32>,
}

@group(0) @binding(0) var input_texture: texture_2d<f32>;
@group(0) @binding(1) var input_sampler: sampler;
@group(0) @binding(2) var<uniform> params: ColorMatrixParams;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VertexOutput {
    var positions = array<vec2<f32>, 4>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0,  1.0),
    );
    var uvs = array<vec2<f32>, 4>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
    );
    var out: VertexOutput;
    out.position = vec4<f32>(positions[vi], 0.0, 1.0);
    out.uv = uvs[vi];
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let texel = textureSample(input_texture, input_sampler, in.uv);
    let a = texel.a;

    var straight_rgb: vec3<f32>;
    if (a > 0.0) {
        straight_rgb = texel.rgb / a;
    } else {
        straight_rgb = vec3<f32>(0.0, 0.0, 0.0);
    }
    let c = vec4<f32>(straight_rgb, a);

    let out_r = dot(params.row0, c) + params.bias.x;
    let out_g = dot(params.row1, c) + params.bias.y;
    let out_b = dot(params.row2, c) + params.bias.z;
    let out_a = dot(params.row3, c) + params.bias.w;

    let rgb = clamp(vec3<f32>(out_r, out_g, out_b), vec3<f32>(0.0), vec3<f32>(1.0));
    let alpha = clamp(out_a, 0.0, 1.0);
    return vec4<f32>(rgb * alpha, alpha);
}
