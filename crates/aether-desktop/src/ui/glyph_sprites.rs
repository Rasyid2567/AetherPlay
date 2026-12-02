use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use ab_glyph::{point, Font, FontVec, GlyphId, PxScale, ScaleFont};
use iced::advanced::image as adv_image;
use iced::widget::image::Handle as ImageHandle;

const SUPERSAMPLE: f32 = 2.0;
const CRISP_PAD_PX: usize = 2;
const GLOW_PAD_PX: usize = 22;

#[derive(Clone, Copy, Debug)]
pub struct SpriteCharPlacement {
    pub ch: char,
    pub rel_x: f32,
    pub advance: f32,
}

pub struct GlowGlyphSprite {
    pub handle: ImageHandle,
    _alloc: adv_image::Allocation,
    pub offset_x: f32,
    pub offset_y: f32,
    pub width: f32,
    pub height: f32,
}

pub struct CachedGlyphSprite {
    pub crisp: ImageHandle,
    _crisp_alloc: adv_image::Allocation,
    pub offset_x: f32,
    pub offset_y: f32,
    pub width: f32,
    pub height: f32,
    pub glow: Option<GlowGlyphSprite>,
}

/// CPU-rasterized subpixel glyph + separable Gaussian glow sprite atlas for jitter-free GPU animation.
pub struct GlyphSpriteAtlas {
    font: FontVec,
    pub base_size: f32,
    px_scale: PxScale,
    pub baseline_y: f32,
    cache: HashMap<char, CachedGlyphSprite>,
}

impl GlyphSpriteAtlas {
    pub fn load_default(base_size: f32) -> Option<Self> {
        let font = load_bold_ui_font()?;
        let upem = font.units_per_em().unwrap_or(1000.0).max(1.0);
        let px_scale = PxScale::from(base_size * font.height_unscaled() / upem);
        let scaled = font.as_scaled(px_scale);
        let line_height = base_size * 1.24;
        let glyph_height = scaled.ascent() - scaled.descent();
        let baseline_y = (line_height - glyph_height) * 0.5 + scaled.ascent();

        Some(Self {
            font,
            base_size,
            px_scale,
            baseline_y,
            cache: HashMap::new(),
        })
    }

    pub fn space_width(&self, font_size: f32) -> f32 {
        let scaled = self.font.as_scaled(self.px_scale);
        let adv = scaled.h_advance(self.font.glyph_id(' '));
        (adv * (font_size / self.base_size)).max(font_size * 0.24)
    }

    pub fn supports_word(&self, word: &str) -> bool {
        !word.is_empty()
            && word.chars().all(|c| {
                (c.is_ascii_graphic() || ('\u{00C0}'..='\u{024F}').contains(&c))
                    && self.font.glyph_id(c) != GlyphId(0)
            })
    }

    pub fn measure_word(&self, word: &str, font_size: f32) -> (f32, f32, Vec<SpriteCharPlacement>) {
        let scaled = self.font.as_scaled(self.px_scale);
        let ratio = font_size / self.base_size;
        let mut cursor_x = 0.0f32;
        let mut prev_id: Option<GlyphId> = None;
        let mut placements = Vec::with_capacity(word.chars().count());

        for ch in word.chars() {
            let gid = self.font.glyph_id(ch);
            if let Some(prev) = prev_id {
                cursor_x += scaled.kern(prev, gid) * ratio;
            }
            let adv = scaled.h_advance(gid) * ratio;
            placements.push(SpriteCharPlacement {
                ch,
                rel_x: cursor_x,
                advance: adv,
            });
            cursor_x += adv;
            prev_id = Some(gid);
        }

        (cursor_x.max(1.0), font_size * 1.24, placements)
    }

    pub fn ensure_char_loaded<R: adv_image::Renderer<Handle = ImageHandle>>(
        &mut self,
        ch: char,
        need_glow: bool,
        renderer: &R,
    ) {
        let has_crisp = self.cache.contains_key(&ch);
        if !has_crisp {
            if let Some(entry) = self.rasterize_crisp(ch, renderer) {
                self.cache.insert(ch, entry);
            } else {
                return;
            }
        }

        if need_glow {
            let missing_glow = self
                .cache
                .get(&ch)
                .map(|c| c.glow.is_none())
                .unwrap_or(false);
            if missing_glow {
                let glow = self.rasterize_glow(ch, renderer);
                if let Some(entry) = self.cache.get_mut(&ch) {
                    entry.glow = glow;
                }
            }
        }
    }

    pub fn get(&self, ch: char) -> Option<&CachedGlyphSprite> {
        self.cache.get(&ch)
    }

    fn rasterize_crisp<R: adv_image::Renderer<Handle = ImageHandle>>(
        &self,
        ch: char,
        renderer: &R,
    ) -> Option<CachedGlyphSprite> {
        let gid = self.font.glyph_id(ch);
        let ss_scale = PxScale::from(self.px_scale.y * SUPERSAMPLE);
        let glyph = gid.with_scale_and_position(ss_scale, point(0.0, 0.0));

        let Some(outlined) = self.font.outline_glyph(glyph) else {
            let empty = ImageHandle::from_rgba(1, 1, vec![255, 255, 255, 0]);
            let alloc = renderer.load_image(&empty).ok()?;
            return Some(CachedGlyphSprite {
                crisp: empty,
                _crisp_alloc: alloc,
                offset_x: 0.0,
                offset_y: 0.0,
                width: 0.0,
                height: 0.0,
                glow: None,
            });
        };

        let pxb = outlined.px_bounds();
        let gw = (pxb.width().ceil() as usize).max(1);
        let gh = (pxb.height().ceil() as usize).max(1);
        let w = gw + CRISP_PAD_PX * 2;
        let h = gh + CRISP_PAD_PX * 2;
        let mut rgba = vec![255u8; w * h * 4];
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 0;
        }

        outlined.draw(|gx, gy, cov| {
            let x = gx as usize + CRISP_PAD_PX;
            let y = gy as usize + CRISP_PAD_PX;
            if x < w && y < h {
                let a = (cov.clamp(0.0, 1.0) * 255.0).round() as u8;
                rgba[(y * w + x) * 4 + 3] = a;
            }
        });

        let crisp = ImageHandle::from_rgba(w as u32, h as u32, rgba);
        let alloc = renderer.load_image(&crisp).ok()?;
        Some(CachedGlyphSprite {
            crisp,
            _crisp_alloc: alloc,
            offset_x: (pxb.min.x - CRISP_PAD_PX as f32) / SUPERSAMPLE,
            offset_y: (pxb.min.y - CRISP_PAD_PX as f32) / SUPERSAMPLE,
            width: w as f32 / SUPERSAMPLE,
            height: h as f32 / SUPERSAMPLE,
            glow: None,
        })
    }

    fn rasterize_glow<R: adv_image::Renderer<Handle = ImageHandle>>(
        &self,
        ch: char,
        renderer: &R,
    ) -> Option<GlowGlyphSprite> {
        let gid = self.font.glyph_id(ch);
        let glyph = gid.with_scale_and_position(self.px_scale, point(0.0, 0.0));
        let outlined = self.font.outline_glyph(glyph)?;
        let pxb = outlined.px_bounds();
        let gw = (pxb.width().ceil() as usize).max(1);
        let gh = (pxb.height().ceil() as usize).max(1);
        let w = gw + GLOW_PAD_PX * 2;
        let h = gh + GLOW_PAD_PX * 2;

        let mut cov_buf = vec![0.0f32; w * h];
        outlined.draw(|gx, gy, cov| {
            let x = gx as usize + GLOW_PAD_PX;
            let y = gy as usize + GLOW_PAD_PX;
            if x < w && y < h {
                cov_buf[y * w + x] = cov.clamp(0.0, 1.0);
            }
        });

        let inner = separable_gaussian_blur(&cov_buf, w, h, 2.6, 8);
        let outer = separable_gaussian_blur(&cov_buf, w, h, 7.8, 20);

        let mut rgba = vec![255u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                let g = (inner[idx] * 0.52 + outer[idx] * 0.78).clamp(0.0, 1.0);
                let a_lin = g.powf(1.85).clamp(0.0, 1.0);
                let a_u8 = if a_lin <= 0.0002 {
                    0
                } else {
                    let h1 = ((x as u32)
                        .wrapping_mul(374761393)
                        .wrapping_add((y as u32).wrapping_mul(668265263))
                        >> 16)
                        & 0xFF;
                    let h2 = ((x as u32)
                        .wrapping_mul(1274126177)
                        .wrapping_add((y as u32).wrapping_mul(2246822519))
                        >> 16)
                        & 0xFF;
                    let tri = (h1 as f32 / 255.0 + h2 as f32 / 255.0) * 0.5 - 0.5;
                    (a_lin * 255.0 + tri).clamp(0.0, 255.0).round() as u8
                };
                rgba[idx * 4 + 3] = a_u8;
            }
        }

        let handle = ImageHandle::from_rgba(w as u32, h as u32, rgba);
        let alloc = renderer.load_image(&handle).ok()?;
        Some(GlowGlyphSprite {
            handle,
            _alloc: alloc,
            offset_x: pxb.min.x - GLOW_PAD_PX as f32,
            offset_y: pxb.min.y - GLOW_PAD_PX as f32,
            width: w as f32,
            height: h as f32,
        })
    }
}

fn separable_gaussian_blur(
    src: &[f32],
    w: usize,
    h: usize,
    sigma: f32,
    radius: usize,
) -> Vec<f32> {
    let mut kernel = Vec::with_capacity(radius * 2 + 1);
    let denom = 2.0 * sigma * sigma;
    let mut sum = 0.0f32;
    for i in -(radius as isize)..=(radius as isize) {
        let v = (-(i * i) as f32 / denom).exp();
        kernel.push(v);
        sum += v;
    }
    for k in &mut kernel {
        *k /= sum.max(1e-6);
    }

    let mut horiz = vec![0.0f32; w * h];
    let r = radius as isize;
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut acc = 0.0f32;
            let xi = x as isize;
            for (ki, &kw) in kernel.iter().enumerate() {
                let sx = xi + (ki as isize - r);
                if sx >= 0 && (sx as usize) < w {
                    acc += src[row + sx as usize] * kw;
                }
            }
            horiz[row + x] = acc;
        }
    }

    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        let yi = y as isize;
        for x in 0..w {
            let mut acc = 0.0f32;
            for (ki, &kw) in kernel.iter().enumerate() {
                let sy = yi + (ki as isize - r);
                if sy >= 0 && (sy as usize) < h {
                    acc += horiz[(sy as usize) * w + x] * kw;
                }
            }
            out[y * w + x] = acc;
        }
    }
    out
}

fn load_bold_ui_font() -> Option<FontVec> {
    let candidates = [
        "/usr/share/fonts/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(Path::new(path)) {
            if let Ok(font) = FontVec::try_from_vec(bytes) {
                return Some(font);
            }
        }
    }
    if let Ok(out) = Command::new("fc-match")
        .args(["-f", "%{file}", "Noto Sans:bold"])
        .output()
    {
        if out.status.success() {
            let resolved = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !resolved.is_empty() {
                if let Ok(bytes) = std::fs::read(resolved) {
                    if let Ok(font) = FontVec::try_from_vec(bytes) {
                        return Some(font);
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separable_blur_is_smooth_bell_curve() {
        let w = 21;
        let h = 21;
        let mut impulse = vec![0.0f32; w * h];
        impulse[10 * w + 10] = 1.0;
        let blurred = separable_gaussian_blur(&impulse, w, h, 2.5, 6);
        let center = blurred[10 * w + 10];
        let near = blurred[10 * w + 12];
        let far = blurred[10 * w + 15];
        assert!(center > near && near > far && far > 0.0);
        assert!(blurred.iter().all(|&v| v >= 0.0));
    }

    #[test]
    fn default_atlas_measures_dont_when_font_available() {
        if let Some(atlas) = GlyphSpriteAtlas::load_default(34.0) {
            assert!(atlas.supports_word("don't"));
            let (w, h, chars) = atlas.measure_word("don't", 34.0);
            assert!(w > 20.0);
            assert!(h > 30.0);
            assert_eq!(chars.len(), 5);
        }
    }
}
