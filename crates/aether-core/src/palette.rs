use image::imageops::FilterType;

use crate::models::AccentPalette;

/// Extracts a legible primary accent color and 4 ambient mesh colors from encoded image bytes.
pub fn extract_palette_from_bytes(bytes: &[u8]) -> Option<AccentPalette> {
    let img = image::load_from_memory(bytes).ok()?;
    let small = img.resize_exact(32, 32, FilterType::Triangle).to_rgba8();

    #[derive(Clone, Copy, Default)]
    struct Bucket {
        count: u32,
        r_sum: f32,
        g_sum: f32,
        b_sum: f32,
        sat_sum: f32,
    }

    let mut buckets = [Bucket::default(); 12];
    let mut all_r = 0.0f32;
    let mut all_g = 0.0f32;
    let mut all_b = 0.0f32;
    let mut total = 0.0f32;

    for pixel in small.pixels() {
        let [r8, g8, b8, a8] = pixel.0;
        if a8 < 64 {
            continue;
        }
        let r = r8 as f32 / 255.0;
        let g = g8 as f32 / 255.0;
        let b = b8 as f32 / 255.0;
        all_r += r;
        all_g += g;
        all_b += b;
        total += 1.0;

        let (h, s, l) = rgb_to_hsl(r, g, b);
        if l < 0.08 || l > 0.92 {
            continue;
        }
        let hue_idx = ((h * 12.0).floor() as usize).min(11);
        let entry = &mut buckets[hue_idx];
        entry.count += 1;
        entry.r_sum += r;
        entry.g_sum += g;
        entry.b_sum += b;
        entry.sat_sum += s;
    }

    if total == 0.0 {
        return None;
    }

    let mut ranked: Vec<(f32, [f32; 3])> = buckets
        .iter()
        .filter(|b| b.count > 0)
        .map(|b| {
            let n = b.count as f32;
            let avg_s = b.sat_sum / n;
            let score = n * (0.35 + avg_s * 1.8);
            let rgb = [b.r_sum / n, b.g_sum / n, b.b_sum / n];
            (score, rgb)
        })
        .collect();

    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    let fallback = [all_r / total, all_g / total, all_b / total];
    let dominant = ranked.first().map(|(_, rgb)| *rgb).unwrap_or(fallback);

    // Legible accent on dark obsidian surfaces: HSL saturation 0.45..0.85, lightness 0.55..0.72
    let (h, s, l) = rgb_to_hsl(dominant[0], dominant[1], dominant[2]);
    let accent = hsl_to_rgb(h, s.clamp(0.45, 0.85), l.clamp(0.55, 0.72));

    // Four rich ambient mesh colors tuned for dark Apple Music lyrics background
    let mut mesh = [[0.0f32; 3]; 4];
    for i in 0..4 {
        let base = ranked
            .get(i)
            .map(|(_, rgb)| *rgb)
            .unwrap_or_else(|| {
                let shift = (i as f32 * 0.14) % 1.0;
                hsl_to_rgb((h + shift) % 1.0, s.clamp(0.35, 0.75), 0.24)
            });
        let (mh, ms, ml) = rgb_to_hsl(base[0], base[1], base[2]);
        mesh[i] = hsl_to_rgb(mh, ms.clamp(0.32, 0.78), ml.clamp(0.16, 0.36));
    }

    Some(AccentPalette { accent, mesh })
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    if (max - min).abs() < 1e-5 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() < 1e-5 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-5 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    (h.rem_euclid(1.0), s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    if s <= 1e-5 {
        return [l, l, l];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue_to_rgb = |t: f32| -> f32 {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [
        hue_to_rgb(h + 1.0 / 3.0),
        hue_to_rgb(h),
        hue_to_rgb(h - 1.0 / 3.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use std::io::Cursor;

    #[test]
    fn extract_palette_from_synthetic_png() {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_fn(40, 40, |x, _y| {
            if x < 25 {
                Rgba([30, 120, 230, 255])
            } else {
                Rgba([210, 50, 110, 255])
            }
        });
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let palette = extract_palette_from_bytes(&png).expect("palette");
        assert!(palette.accent[2] > palette.accent[0]);
        for c in palette.mesh {
            assert!(c.iter().all(|v| (0.0..=1.0).contains(v)));
        }
    }
}
