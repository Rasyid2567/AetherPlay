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

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let t = u.time_intensity_res.x;
    let intensity = u.time_intensity_res.y;
    let res = max(u.time_intensity_res.zw, vec2<f32>(1.0, 1.0));
    let aspect = res.x / res.y;

    let p = vec2<f32>((in.uv.x - 0.5) * aspect, in.uv.y - 0.5);

    // Four organic drifting mesh centers mimicking Liner Kawarp / Apple Music motion.
    let c0 = vec2<f32>(sin(t * 0.19) * 0.42, cos(t * 0.13) * 0.34);
    let c1 = vec2<f32>(cos(t * 0.16 + 1.8) * 0.46, sin(t * 0.21 + 0.7) * 0.38);
    let c2 = vec2<f32>(sin(t * 0.14 + 3.4) * 0.38, cos(t * 0.18 + 2.5) * 0.40);
    let c3 = vec2<f32>(cos(t * 0.11 + 4.9) * 0.48, sin(t * 0.15 + 3.9) * 0.32);

    let w0 = exp(-3.2 * dot(p - c0, p - c0));
    let w1 = exp(-2.9 * dot(p - c1, p - c1));
    let w2 = exp(-3.4 * dot(p - c2, p - c2));
    let w3 = exp(-2.7 * dot(p - c3, p - c3));

    let weight_sum = max(w0 + w1 + w2 + w3, 0.0001);
    var col = (
        u.colors[0].rgb * w0 +
        u.colors[1].rgb * w1 +
        u.colors[2].rgb * w2 +
        u.colors[3].rgb * w3
    ) / weight_sum;

    // For calm shell mode (intensity < 0.65), bias color bloom softly from top-left toward obsidian.
    let top_glow = clamp(1.18 - in.uv.y * 1.15, 0.18, 1.0);
    let shell_mix = mix(top_glow, 1.0, smoothstep(0.42, 0.85, intensity));

    let vignette = clamp(1.12 - length(p) * 0.45, 0.45, 1.0);
    let base = vec3<f32>(0.031, 0.031, 0.043);
    col = mix(base, col * vignette, intensity * shell_mix);

    // Subtle triangular dither to prevent gradient banding on dark 8-bit displays.
    let dither = (hash12(in.pos.xy) - 0.5) / 255.0;
    col = clamp(col + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0));

    return vec4<f32>(col, 1.0);
}
