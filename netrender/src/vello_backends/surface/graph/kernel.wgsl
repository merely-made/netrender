// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0

// One dispatched filter primitive (one axis for separable filters). Surfaces
// hold premultiplied sRGB. Work in the primitive's interpolation space, and
// unpremultiply only for the formulas defined on straight color channels.
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var other: texture_2d<f32>;
@group(0) @binding(2) var dst: texture_storage_2d<rgba8unorm, write>;
// opcode, linearRGB, output clip, input bounds, primitive-specific data.
@group(0) @binding(3) var<storage, read> p: array<f32>;

fn straight(c: vec4f) -> vec4f {
    if c.a <= 0.0 { return vec4f(0.0); }
    return vec4f(saturate(c.rgb / c.a), c.a);
}

fn premul(c: vec4f) -> vec4f {
    let s = saturate(c);
    return vec4f(s.rgb * s.a, s.a);
}

fn to_working(srgb: vec3f) -> vec3f {
    let c = saturate(srgb);
    if p[1] == 0.0 { return c; }
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

fn to_storage(c: vec4f) -> vec4f {
    let a = saturate(c.a);
    let rgb = clamp(c.rgb, vec3f(0.0), vec3f(a));
    if p[1] == 0.0 || a == 0.0 { return vec4f(rgb, a); }
    let s = rgb / a;
    let srgb = select(1.055 * pow(s, vec3f(1.0 / 2.4)) - 0.055, 12.92 * s, s <= vec3f(0.0031308));
    return vec4f(saturate(srgb) * a, a);
}

fn read_pixel(tex: texture_2d<f32>, q: vec2i) -> vec4f {
    if any(q < vec2i(0)) || any(q >= vec2i(textureDimensions(tex))) { return vec4f(0.0); }
    let c = textureLoad(tex, q, 0);
    if p[1] == 0.0 { return c; }
    return vec4f(to_working(straight(c).rgb) * c.a, c.a);
}

// Integer locations are texel centers. Test the footprint before converting
// to integer, since authored offsets can exceed the entire surface.
fn bilinear(q: vec2f) -> vec4f {
    if any(q <= vec2f(-1.0)) || any(q >= vec2f(textureDimensions(src))) { return vec4f(0.0); }
    let i = vec2i(floor(q));
    let f = fract(q);
    let c = read_pixel(src, i);
    if all(f == vec2f(0.0)) { return c; }
    let row0 = mix(c, read_pixel(src, i + vec2i(1, 0)), f.x);
    let row1 = mix(read_pixel(src, i + vec2i(0, 1)), read_pixel(src, i + vec2i(1, 1)), f.x);
    return mix(row0, row1, f.y);
}

fn axis_step(axis: f32) -> vec2i {
    return select(vec2i(1, 0), vec2i(0, 1), axis != 0.0);
}

fn gaussian(q: vec2i) -> vec4f {
    let sigma = p[10];
    if sigma <= 0.0 { return read_pixel(src, q); }
    let step_dir = axis_step(p[11]);
    let size = textureDimensions(src);
    let radius = i32(min(ceil(3.0 * sigma), 3.0 * f32(max(size.x, size.y))));
    var sum = read_pixel(src, q);
    var total = 1.0;
    // Include the weight of transparent taps in the denominator.
    for (var i = 1; i <= radius; i++) {
        let d = f32(i) / sigma;
        let w = exp(-0.5 * d * d);
        let offset = step_dir * i;
        sum += (read_pixel(src, q - offset) + read_pixel(src, q + offset)) * w;
        total += 2.0 * w;
    }
    return sum / total;
}

fn morphology(q: vec2i) -> vec4f {
    let dilate = p[10] != 0.0;
    let step_dir = axis_step(p[12]);
    let extent = i32(textureDimensions(src)[u32(step_dir.y)]);
    let radius = i32(clamp(p[11], 0.0, f32(extent)));
    var c = read_pixel(src, q);
    for (var i = 1; i <= radius; i++) {
        let left = read_pixel(src, q - step_dir * i);
        let right = read_pixel(src, q + step_dir * i);
        c = select(min(c, min(left, right)), max(c, max(left, right)), dilate);
    }
    return c;
}

fn color_matrix(q: vec2i) -> vec4f {
    let c = straight(read_pixel(src, q));
    var result: vec4f;
    for (var i = 0u; i < 4u; i++) {
        let k = 10u + 5u * i;
        var value = p[k + 4u];
        for (var j = 0u; j < 4u; j++) {
            value += p[k + j] * c[j];
        }
        result[i] = value;
    }
    return premul(result);
}

fn transfer(q: vec2i) -> vec4f {
    var c = straight(read_pixel(src, q));
    var k = 10u;
    let end = arrayLength(&p);
    for (var i = 0u; i < 4u && k < end; i++) {
        let kind = u32(p[k]);
        k++;
        let x = c[i];
        switch kind {
            case 1u, 2u: {
                if k >= end { break; }
                let n = min(u32(p[k]), end - k - 1u);
                k++;
                if n != 0u {
                    if kind == 1u {
                        let at = x * f32(n - 1u);
                        let j = min(u32(at), n - 1u);
                        c[i] = mix(p[k+j], p[k+min(j+1u, n-1u)], fract(at));
                    } else {
                        c[i] = p[k + min(u32(x * f32(n)), n - 1u)];
                    }
                    k += n;
                }
            }
            case 3u: {
                if end - k < 2u { return vec4f(0.0); }
                c[i] = p[k] * x + p[k+1u];
                k += 2u;
            }
            case 4u: {
                if end - k < 3u { return vec4f(0.0); }
                let exponent = p[k+1u];
                var value = 1.0;
                if x == 0.0 && exponent < 0.0 {
                    value = 3.402823e38;
                } else if exponent != 0.0 {
                    value = pow(x, exponent);
                }
                c[i] = p[k] * value + p[k+2u];
                k += 3u;
            }
            default: {}
        }
    }
    return premul(c);
}

fn bounds_lo() -> vec2i { return max(vec2i(0), vec2i(i32(p[6]), i32(p[7]))); }
fn bounds_hi() -> vec2i { return min(vec2i(textureDimensions(src)), vec2i(i32(p[8]), i32(p[9]))); }

fn edge_pixel(q: vec2i, mode: u32) -> vec4f {
    let lo = bounds_lo();
    let hi = bounds_hi();
    let extent = hi - lo;
    if any(extent <= vec2i(0)) { return vec4f(0.0); }
    if mode == 0u { return read_pixel(src, clamp(q, lo, hi - vec2i(1))); }
    if mode == 1u { return read_pixel(src, lo + ((q - lo) % extent + extent) % extent); }
    if any(q < lo) || any(q >= hi) { return vec4f(0.0); }
    return read_pixel(src, q);
}

fn convolve(q: vec2i) -> vec4f {
    let width = u32(p[10]);
    let height = u32(p[11]);
    let origin = q - vec2i(i32(p[12]), i32(p[13]));
    let divisor = p[14];
    let bias = p[15];
    let edge = u32(p[16]);
    let preserve = p[17] != 0.0;
    if width == 0u || height == 0u || divisor == 0.0 || arrayLength(&p) < 18u ||
        height > (arrayLength(&p) - 18u) / width { return vec4f(0.0); }
    var sum = vec4f(0.0);
    let count = width * height;
    for (var i = 0u; i < count; i++) {
        let pos = origin + vec2i(i32(i % width), i32(i / width));
        var c = edge_pixel(pos, edge);
        if preserve { c = straight(c); }
        sum += c * p[18u + count - 1u - i];
    }
    let rgb = sum.rgb / divisor;
    if preserve { return premul(vec4f(rgb + bias, read_pixel(src, q).a)); }
    let alpha = saturate(sum.a / divisor + bias);
    return vec4f(rgb + bias * alpha, alpha);
}

// feTurbulence: a seeded permutation followed by four planes of 2D
// gradients. Hash once per corner for all four independent color channels.
fn lattice_index(cell: f32, period: f32) -> u32 {
    var v = cell;
    if period > 0.0 { v = v % period; if v < 0.0 { v += period; } }
    return u32(i32(v % 256.0)) & 255u;
}

fn gradient_dot(x: u32, y: u32, delta: vec2f) -> vec4f {
    let idx = (u32(p[16u + x]) + y) & 255u;
    let base = 272u + 2u * (u32(p[16u + idx]) & 255u);
    var value: vec4f;
    for (var i = 0u; i < 4u; i++) {
        let k = base + 512u * i;
        value[i] = dot(vec2f(p[k], p[k+1u]), delta);
    }
    return value;
}

fn turbulence(q: vec2i) -> vec4f {
    if arrayLength(&p) < 2322u { return vec4f(0.0); }
    var pos = (vec2f(q) + vec2f(p[2320], p[2321]) + 0.5) * vec2f(p[10], p[11]);
    let octaves = min(u32(p[12]), 24u);
    let fractal = p[13] != 0.0;
    var period = vec2f(p[14], p[15]);
    var sum = vec4f(0.0);
    var weight = 1.0;
    for (var i = 0u; i < octaves; i++) {
        let cell = floor(pos);
        let f = fract(pos);
        let t = f * f * (3.0 - 2.0 * f);
        let x0 = lattice_index(cell.x, period.x);
        let x1 = lattice_index(cell.x + 1.0, period.x);
        let y0 = lattice_index(cell.y, period.y);
        let y1 = lattice_index(cell.y + 1.0, period.y);
        let row0 = mix(gradient_dot(x0, y0, f), gradient_dot(x1, y0, f - vec2f(1, 0)), t.x);
        let row1 = mix(gradient_dot(x0, y1, f - vec2f(0, 1)), gradient_dot(x1, y1, f - 1.0), t.x);
        let value = mix(row0, row1, t.y);
        sum += weight * select(abs(value), value, fractal);
        pos *= 2.0;
        period *= 2.0;
        weight *= 0.5;
    }
    return premul(select(sum, sum * 0.5 + 0.5, fractal));
}

fn composite(a: vec4f, b: vec4f) -> vec4f {
    switch u32(p[10]) {
        case 1u: { return a * b.a; }
        case 2u: { return a * (1.0 - b.a); }
        case 3u: { return a * b.a + b * (1.0 - a.a); }
        case 4u: { return a * (1.0 - b.a) + b * (1.0 - a.a); }
        case 5u: { return p[11] * a * b + p[12] * a + p[13] * b + p[14]; }
        case 6u: { return a + b; }
        default: { return a + b * (1.0 - a.a); }
    }
}

// Blend functions accept straight backdrop and source, in that order.
fn hard_light(b: f32, s: f32) -> f32 {
    if s <= 0.5 { return 2.0 * b * s; }
    return 1.0 - 2.0 * (1.0 - b) * (1.0 - s);
}

fn blend_channel(b: f32, s: f32, mode: u32) -> f32 {
    switch mode {
        case 1u: { return b * s; }
        case 2u: { return b + s - b * s; }
        case 3u: { return min(b, s); }
        case 4u: { return max(b, s); }
        case 5u: { return hard_light(s, b); }
        case 6u: {
            if b == 0.0 { return 0.0; }
            if s == 1.0 { return 1.0; }
            return min(1.0, b / (1.0 - s));
        }
        case 7u: {
            if b == 1.0 { return 1.0; }
            if s == 0.0 { return 0.0; }
            return 1.0 - min(1.0, (1.0 - b) / s);
        }
        case 8u: { return hard_light(b, s); }
        case 9u: {
            if s <= 0.5 { return b - (1.0 - 2.0 * s) * b * (1.0 - b); }
            let d = select(sqrt(b), ((16.0 * b - 12.0) * b + 4.0) * b, b <= 0.25);
            return b + (2.0 * s - 1.0) * (d - b);
        }
        case 10u: { return abs(b - s); }
        case 11u: { return b + s - 2.0 * b * s; }
        default: { return s; }
    }
}

fn lum(c: vec3f) -> f32 { return dot(c, vec3f(0.30, 0.59, 0.11)); }
fn lowest(c: vec3f) -> f32 { return min(min(c.r, c.g), c.b); }
fn highest(c: vec3f) -> f32 { return max(max(c.r, c.g), c.b); }
fn sat(c: vec3f) -> f32 { return highest(c) - lowest(c); }

fn set_sat(c: vec3f, amount: f32) -> vec3f {
    let range_c = sat(c);
    if range_c == 0.0 { return vec3f(0.0); }
    return (c - lowest(c)) * (amount / range_c);
}

fn set_lum(c: vec3f, l: f32) -> vec3f {
    var result = c + (l - lum(c));
    let n = lowest(result);
    let x = highest(result);
    if n < 0.0 { result = l + (result - l) * (l / (l - n)); }
    if x > 1.0 { result = l + (result - l) * ((1.0 - l) / (x - l)); }
    return result;
}

fn blend_color(b: vec3f, s: vec3f, mode: u32) -> vec3f {
    switch mode {
        case 12u: { return set_lum(set_sat(s, sat(b)), lum(b)); }
        case 13u: { return set_lum(set_sat(b, sat(s)), lum(b)); }
        case 14u: { return set_lum(s, lum(b)); }
        case 15u: { return set_lum(b, lum(s)); }
        default: {
            return vec3f(blend_channel(b.r, s.r, mode),
                         blend_channel(b.g, s.g, mode),
                         blend_channel(b.b, s.b, mode));
        }
    }
}

fn blend(a: vec4f, b: vec4f) -> vec4f {
    let color = blend_color(straight(b).rgb, straight(a).rgb, u32(p[10]));
    let rgb = (1.0 - b.a) * a.rgb + (1.0 - a.a) * b.rgb + (a.a * b.a) * color;
    return vec4f(rgb, a.a + b.a * (1.0 - a.a));
}

fn unit_vector(v: vec3f) -> vec3f {
    if all(v == vec3f(0.0)) { return vec3f(0.0); }
    return normalize(v);
}

// SVG's Sobel factor is 1/4 in the interior. At an edge, omit
// missing rows and double a one-sided difference in the other axis.
fn slope(q: vec2i, axis: vec2i) -> f32 {
    let lo = bounds_lo();
    let hi = bounds_hi();
    let has_prev = all(q - axis >= lo);
    let has_next = all(q + axis < hi);
    if !has_prev && !has_next { return 0.0; }
    let prev = select(q, q - axis, has_prev);
    let next = select(q, q + axis, has_next);
    var sum = 0.0;
    var weight = 0.0;
    for (var j = -1; j <= 1; j++) {
        let delta = j * axis.yx;
        if any(q + delta < lo) || any(q + delta >= hi) { continue; }
        let w = select(1.0, 2.0, j == 0);
        sum += w * (textureLoad(src, next + delta, 0).a - textureLoad(src, prev + delta, 0).a);
        weight += w;
    }
    return sum * select(2.0, 1.0, has_prev && has_next) / weight;
}

fn lighting(q: vec2i) -> vec4f {
    let specular = p[10] != 0.0;
    let scale = p[11];
    var intensity = p[12];
    let color = to_working(vec3f(p[14], p[15], p[16]));
    let kind = u32(p[17]);
    var normal = vec3f(0.0, 0.0, 1.0);
    if all(q >= bounds_lo()) && all(q < bounds_hi()) {
        let grad = vec2f(slope(q, vec2i(1, 0)), slope(q, vec2i(0, 1)));
        normal = normalize(vec3f(-scale * grad, 1.0));
    }
    var light: vec3f;
    if kind == 0u {
        let azimuth = radians(p[18]);
        let elevation = radians(p[19]);
        light = vec3f(cos(azimuth) * cos(elevation), sin(azimuth) * cos(elevation), sin(elevation));
    } else {
        let pos = vec3f(vec2f(q) + 0.5, scale * textureLoad(src, q, 0).a);
        let lamp = vec3f(p[18], p[19], p[20]);
        light = unit_vector(lamp - pos);
        if kind == 2u {
            let direction = unit_vector(vec3f(p[21], p[22], p[23]) - lamp);
            let cosine = dot(-light, direction);
            if cosine <= 0.0 || cosine < cos(radians(p[25])) {
                intensity = 0.0;
            } else {
                intensity *= pow(min(cosine, 1.0), p[24]);
            }
        }
    }
    if specular {
        let halfway = unit_vector(light + vec3f(0.0, 0.0, 1.0));
        let factor = pow(saturate(dot(normal, halfway)), p[13]);
        // SVG defines specular RGB as already associated with max(R,G,B).
        let rgb = saturate(color * (intensity * factor));
        return vec4f(rgb, highest(rgb));
    }
    return vec4f(color * (intensity * saturate(dot(normal, light))), 1.0);
}

fn evaluate(q: vec2i) -> vec4f {
    switch u32(p[0]) {
        case 0u: { return read_pixel(src, q); }
        case 1u: { return gaussian(q); }
        case 2u: {
            let mask = bilinear(vec2f(q) - vec2f(p[10], p[11])).a;
            return premul(vec4f(to_working(vec3f(p[12], p[13], p[14])), p[15] * mask));
        }
        case 3u: { return color_matrix(q); }
        case 7u: { return transfer(q); }
        case 8u: { return convolve(q); }
        case 9u: { return turbulence(q); }
        case 10u: { return vec4f(0.0, 0.0, 0.0, textureLoad(src, q, 0).a); }
        case 12u: { return bilinear(vec2f(q) - vec2f(p[10], p[11])); }
        case 13u: { return composite(read_pixel(src, q), read_pixel(other, q)); }
        case 14u: { return blend(read_pixel(src, q), read_pixel(other, q)); }
        case 16u: { return morphology(q); }
        case 17u: {
            let map_color = straight(read_pixel(other, q));
            let channels = vec2f(map_color[min(u32(p[12]), 3u)], map_color[min(u32(p[13]), 3u)]);
            return bilinear(vec2f(q) + vec2f(p[10], p[11]) * (channels - 0.5));
        }
        case 18u: { return edge_pixel(q, 1u); }
        case 19u: { return lighting(q); }
        case 20u: { return premul(vec4f(to_working(vec3f(p[10], p[11], p[12])), p[13])); }
        default: { return vec4f(0.0); }
    }
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= textureDimensions(dst)) { return; }
    let q = vec2i(id.xy);
    let lo = vec2i(i32(p[2]), i32(p[3]));
    let hi = vec2i(i32(p[4]), i32(p[5]));
    // Every texel is overwritten, even when reusing a larger previous clip.
    var color = vec4f(0.0);
    if all(q >= lo) && all(q < hi) { color = to_storage(evaluate(q)); }
    // Match scalar RGBA8 rounding at half-integers before UNORM conversion.
    textureStore(dst, q, floor(color * 255.0 + 0.5) / 255.0);
}
