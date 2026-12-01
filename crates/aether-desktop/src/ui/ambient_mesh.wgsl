struct Uniforms {
    time_intensity_res: vec4<f32>,
    colors: array<vec4<f32>, 4>,
}

@group(0) @binding(0)
var<uniform> u: Uniforms;

struct VertexOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VertexOut {
    var out: VertexOut;
    let x = f32((vid << 1u) & 2u);
    let y = f32(vid & 2u);
    out.uv = vec2<f32>(x, y);
    out.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    return out;
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let t = u.time_intensity_res.x;
    let intensity = u.time_intensity_res.y;
    let res = max(u.time_intensity_res.zw, vec2<f32>(1.0, 1.0));
    let aspect = res.x / res.y;

    let p = vec2<f32>((in.uv.x - 0.5) * aspect, in.uv.y - 0.5);

    // Four organic drifting mesh centers mimicking Liner Kawarp / Apple Music motion.
    let rot = sin(t * 0.17) * 0.24;
    let c = cos(rot);
    let s = sin(rot);
    let pr = vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);

    let c0 = vec2<f32>(sin(t * 0.34) * 0.44, cos(t * 0.26) * 0.36);
    let c1 = vec2<f32>(cos(t * 0.28 + 1.8) * 0.48, sin(t * 0.37 + 0.7) * 0.38);
    let c2 = vec2<f32>(sin(t * 0.39 + 3.4) * 0.40, cos(t * 0.31 + 2.5) * 0.42);
    let c3 = vec2<f32>(cos(t * 0.24 + 4.9) * 0.50, sin(t * 0.29 + 3.9) * 0.34);

    let w0 = exp(-3.0 * dot(pr - c0, pr - c0));
    let w1 = exp(-2.7 * dot(pr - c1, pr - c1));
    let w2 = exp(-3.2 * dot(pr - c2, pr - c2));
    let w3 = exp(-2.6 * dot(pr - c3, pr - c3));

    let weight_sum = max(w0 + w1 + w2 + w3, 0.0001);
    var col = (
        u.colors[0].rgb * w0 +
        u.colors[1].rgb * w1 +
        u.colors[2].rgb * w2 +
        u.colors[3].rgb * w3
    ) / weight_sum;

    // Gentle sinusoidal breathing luminosity.
    let breathe = 0.93 + 0.07 * sin(t * 0.85 + length(pr) * 1.8);
    col *= breathe;

    // For calm shell mode (intensity < 0.65), bias color bloom softly from top-left toward obsidian.
    let top_glow = clamp(1.18 - in.uv.y * 1.15, 0.18, 1.0);
    let shell_mix = mix(top_glow, 1.0, smoothstep(0.42, 0.85, intensity));

    let lit = mix(1.08, 0.76, smoothstep(0.10, 0.95, in.uv.x * 0.55 + in.uv.y * 0.45));
    let vignette = clamp(1.06 - length(pr) * 0.36, 0.60, 1.0);
    let base = vec3<f32>(0.062, 0.060, 0.092);
    col = mix(base, col * vignette * lit, intensity * shell_mix);

    // Subtle triangular dither to prevent gradient banding on dark 8-bit displays.
    let dither = (hash12(in.pos.xy) - 0.5) / 255.0;
    col = clamp(col + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0));
    if (u.colors[0].w > 0.5) {
        col = srgb_to_linear(col);
    }

    return vec4<f32>(col, 1.0);
}
