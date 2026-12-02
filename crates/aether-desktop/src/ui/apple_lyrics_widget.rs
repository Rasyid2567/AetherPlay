use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use aether_lyrics::{LyricLine, LyricWord, LyricsDocument, SyncLevel};
use iced::advanced::image::{self as adv_image, FilterMethod, Image as AdvImage};
use iced::advanced::layout;
use iced::advanced::renderer::{self, Quad};
use iced::advanced::text::{
    self, Alignment as TextAlignment, LineHeight, Paragraph, Text, Wrapping,
};
use iced::advanced::widget::{tree, Tree, Widget};
use iced::advanced::{Clipboard, Layout, Shell};
use iced::mouse;
use iced::widget::image::Handle as ImageHandle;
use iced::{
    alignment, Background, Border, Color, Element, Event, Font, Length, Pixels, Point, Rectangle,
    Shadow, Size, Theme, Vector,
};

use crate::message::Message;
use crate::theme::{self, AetherPalette};
use crate::ui::glyph_sprites::{GlyphSpriteAtlas, SpriteCharPlacement};

const MAIN_FONT_SIZE: f32 = 34.0;
const BG_FONT_SIZE: f32 = 21.0;
const ROMAN_FONT_SIZE: f32 = 15.0;
const LEFT_INSET: f32 = 16.0;
const WORD_RISE_PX: f32 = 1.4;

pub fn apple_lyrics_view<'a>(
    doc: &'a LyricsDocument,
    pos_ms: u64,
    anim_time: f32,
    romanization: bool,
    resync_gen: u64,
    pal: AetherPalette,
) -> Element<'a, Message> {
    Element::new(AppleLyricsWidget {
        doc,
        pos_ms,
        anim_time,
        romanization,
        resync_gen,
        pal,
    })
}

pub struct AppleLyricsWidget<'a> {
    doc: &'a LyricsDocument,
    pos_ms: u64,
    anim_time: f32,
    romanization: bool,
    resync_gen: u64,
    pal: AetherPalette,
}

#[derive(Clone)]
struct MeasuredWord<P> {
    para: Option<P>,
    sprite_chars: Vec<SpriteCharPlacement>,
    font_scale: f32,
    start_ms: u64,
    end_ms: u64,
    rel_x: f32,
    rel_y: f32,
    width: f32,
    height: f32,
}

struct MeasuredLine<P> {
    start_ms: u64,
    end_ms: u64,
    is_background: bool,
    base_y: f32,
    height: f32,
    words: Vec<MeasuredWord<P>>,
    plain_para: Option<P>,
    roman_para: Option<P>,
    roman_rel_y: f32,
    roman_height: f32,
    gap_interlude_y: Option<f32>,
    gap_next_start_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LayoutKey {
    line_count: usize,
    first_start_ms: u64,
    content_hash: u64,
    width_px: u32,
    viewport_h_bucket: u32,
    romanization: bool,
    sync_is_plain: bool,
}

struct State<P> {
    cache_key: Option<LayoutKey>,
    lines: Vec<MeasuredLine<P>>,
    total_height: f32,
    intro_interlude_y: Option<f32>,
    intro_first_start_ms: u64,
    line_scroll_y: Vec<f32>,
    line_focus: Vec<f32>,
    manual_scroll_y: f32,
    manual_until: Option<Instant>,
    last_resync_gen: u64,
    last_frame: Instant,
    hovered_line: Option<usize>,
    last_viewport_h: f32,
    glyph_atlas: Option<GlyphSpriteAtlas>,
}

impl<P> Default for State<P> {
    fn default() -> Self {
        Self {
            cache_key: None,
            lines: Vec::new(),
            total_height: 0.0,
            intro_interlude_y: None,
            intro_first_start_ms: 0,
            line_scroll_y: Vec::new(),
            line_focus: Vec::new(),
            manual_scroll_y: 0.0,
            manual_until: None,
            last_resync_gen: 0,
            last_frame: Instant::now(),
            hovered_line: None,
            last_viewport_h: 520.0,
            glyph_atlas: GlyphSpriteAtlas::load_default(MAIN_FONT_SIZE),
        }
    }
}

impl<P: Paragraph<Font = Font>> State<P> {
    fn ensure_layout<R: adv_image::Renderer<Handle = ImageHandle>>(
        &mut self,
        doc: &LyricsDocument,
        avail_width: f32,
        romanization: bool,
        pos_ms: u64,
        viewport_h: f32,
        renderer: &R,
    ) {
        let width_px = avail_width.round().max(240.0) as u32;
        let viewport_h_bucket = ((viewport_h / 24.0).round() as u32).max(8);
        let key = compute_layout_key(doc, width_px, viewport_h_bucket, romanization);
        let rebuilt = self.cache_key.as_ref() != Some(&key);

        if rebuilt {
            self.rebuild_layout(doc, width_px as f32, viewport_h, romanization, renderer);
            self.cache_key = Some(key);

            let active_idx = doc.active_line_index(pos_ms);
            let max_scroll = (self.total_height - viewport_h).max(0.0);
            let init_scroll = target_scroll_for_line(&self.lines, active_idx, viewport_h, max_scroll);
            self.line_scroll_y = vec![init_scroll; self.lines.len()];
            self.line_focus = (0..self.lines.len())
                .map(|i| if active_idx == Some(i) { 1.0 } else { 0.0 })
                .collect();
            self.manual_scroll_y = init_scroll;
            self.hovered_line = None;
        }
    }

    fn rebuild_layout<R: adv_image::Renderer<Handle = ImageHandle>>(
        &mut self,
        doc: &LyricsDocument,
        avail_width: f32,
        viewport_h: f32,
        romanization: bool,
        renderer: &R,
    ) {
        self.lines.clear();
        let max_line_w = (avail_width - LEFT_INSET - 24.0).clamp(220.0, 580.0);
        let top_spacer = (viewport_h * 0.36).clamp(140.0, 380.0);
        let bottom_spacer = (viewport_h * 0.56).clamp(220.0, 520.0);
        let bold_font = theme::font_bold();
        let roman_font = theme::font_medium();

        let main_space_w = self
            .glyph_atlas
            .as_ref()
            .map(|a| a.space_width(MAIN_FONT_SIZE))
            .unwrap_or_else(|| measure_space_width::<P>(bold_font, MAIN_FONT_SIZE));
        let bg_space_w = self
            .glyph_atlas
            .as_ref()
            .map(|a| a.space_width(BG_FONT_SIZE))
            .unwrap_or_else(|| measure_space_width::<P>(bold_font, BG_FONT_SIZE));

        let is_plain = doc.sync_level == SyncLevel::Plain;
        let mut cursor_y = top_spacer;

        if !is_plain {
            if let Some(first) = doc.lines.first() {
                if first.start_ms >= 4000 {
                    self.intro_interlude_y = Some(cursor_y - 34.0);
                    self.intro_first_start_ms = first.start_ms;
                } else {
                    self.intro_interlude_y = None;
                    self.intro_first_start_ms = 0;
                }
            } else {
                self.intro_interlude_y = None;
            }
        } else {
            self.intro_interlude_y = None;
        }

        for (idx, line) in doc.lines.iter().enumerate() {
            if idx > 0 {
                cursor_y += if line.is_background { 8.0 } else { 32.0 };
            }

            let base_y = cursor_y;
            let font_size = if line.is_background {
                BG_FONT_SIZE
            } else {
                MAIN_FONT_SIZE
            };
            let space_w = if line.is_background {
                bg_space_w
            } else {
                main_space_w
            };

            let mut measured_words = Vec::new();
            let mut plain_para = None;
            let mut content_h;

            if is_plain {
                let (clean_txt, shaping) = theme::safe_text(&line.text);
                let para = P::with_text(Text {
                    content: clean_txt.as_str(),
                    bounds: Size::new(max_line_w, f32::INFINITY),
                    size: Pixels(font_size),
                    line_height: LineHeight::Relative(1.24),
                    font: bold_font,
                    align_x: TextAlignment::Left,
                    align_y: alignment::Vertical::Top,
                    shaping,
                    wrapping: Wrapping::WordOrGlyph,
                });
                content_h = para.min_height().max(font_size * 1.24);
                plain_para = Some(para);
            } else {
                let next_start_ms = doc.lines.get(idx + 1).map(|l| l.start_ms);
                let raw_words: Vec<LyricWord> = if !line.words.is_empty() {
                    line.words.clone()
                } else {
                    synthesize_line_words(line, next_start_ms)
                };

                struct WordPrep<P> {
                    para: Option<P>,
                    sprite_chars: Vec<SpriteCharPlacement>,
                    font_scale: f32,
                    start_ms: u64,
                    end_ms: u64,
                    width: f32,
                    height: f32,
                    leading_space: bool,
                    trailing_space: bool,
                    breakable_after: bool,
                }

                let mut preps: Vec<WordPrep<P>> = Vec::with_capacity(raw_words.len());
                for rw in &raw_words {
                    let stripped = theme::strip_astral_emoji(&rw.text);
                    let leading_space = stripped.starts_with(char::is_whitespace);
                    let trailing_space = stripped.ends_with(char::is_whitespace);
                    let trimmed = stripped.trim();
                    if trimmed.is_empty() {
                        if let Some(prev) = preps.last_mut() {
                            if trailing_space || leading_space {
                                prev.trailing_space = true;
                                prev.breakable_after = true;
                            }
                        }
                        continue;
                    }

                    let (word_txt, shaping) = theme::safe_text(trimmed);
                    let non_latin = theme::has_non_latin_script(trimmed);
                    let font_scale = font_size / MAIN_FONT_SIZE;
                    let need_glow =
                        !line.is_background && rw.end_ms.saturating_sub(rw.start_ms) >= 400;

                    let sprite_measure = self.glyph_atlas.as_mut().and_then(|atlas| {
                        if !atlas.supports_word(&word_txt) {
                            return None;
                        }
                        let (sw, sh, chars) = atlas.measure_word(&word_txt, font_size);
                        if sw <= max_line_w && !chars.is_empty() {
                            for sc in &chars {
                                atlas.ensure_char_loaded(sc.ch, need_glow, renderer);
                            }
                            Some((chars, sw, sh))
                        } else {
                            None
                        }
                    });

                    let (para_opt, sprite_chars, width, height) = if let Some((chars, sw, sh)) =
                        sprite_measure
                    {
                        (None, chars, sw, sh)
                    } else {
                        let mut para = P::with_text(Text {
                            content: word_txt.as_str(),
                            bounds: Size::new(max_line_w, f32::INFINITY),
                            size: Pixels(font_size),
                            line_height: LineHeight::Relative(1.24),
                            font: bold_font,
                            align_x: TextAlignment::Left,
                            align_y: alignment::Vertical::Top,
                            shaping,
                            wrapping: Wrapping::None,
                        });
                        if para.min_width() > max_line_w {
                            para = P::with_text(Text {
                                content: word_txt.as_str(),
                                bounds: Size::new(max_line_w, f32::INFINITY),
                                size: Pixels(font_size),
                                line_height: LineHeight::Relative(1.24),
                                font: bold_font,
                                align_x: TextAlignment::Left,
                                align_y: alignment::Vertical::Top,
                                shaping,
                                wrapping: Wrapping::WordOrGlyph,
                            });
                        }
                        let mb = para.min_bounds();
                        (
                            Some(para),
                            Vec::new(),
                            mb.width.min(max_line_w),
                            mb.height.max(font_size * 1.24),
                        )
                    };

                    preps.push(WordPrep {
                        para: para_opt,
                        sprite_chars,
                        font_scale,
                        start_ms: rw.start_ms,
                        end_ms: rw.end_ms.max(rw.start_ms + 30),
                        width,
                        height,
                        leading_space,
                        trailing_space,
                        breakable_after: trailing_space || non_latin,
                    });
                }

                // Group syllables that belong to the same unspaced Latin word so wrapping never splits mid-word.
                let mut rel_x = 0.0f32;
                let mut rel_y = 0.0f32;
                let mut row_h = 0.0f32;
                while !preps.is_empty() {
                    let mut cluster_end = 1usize;
                    while cluster_end < preps.len()
                        && !preps[cluster_end - 1].breakable_after
                        && !preps[cluster_end].leading_space
                    {
                        cluster_end += 1;
                    }

                    let cluster_w: f32 = preps[..cluster_end]
                        .iter()
                        .enumerate()
                        .map(|(off, w)| {
                            let lead = if off > 0 && w.leading_space {
                                space_w
                            } else {
                                0.0
                            };
                            let trail = if off + 1 < cluster_end && w.trailing_space {
                                space_w
                            } else {
                                0.0
                            };
                            lead + w.width + trail
                        })
                        .sum();

                    let first_lead = if rel_x > 0.0 && preps[0].leading_space {
                        space_w
                    } else {
                        0.0
                    };

                    if rel_x > 0.0 && rel_x + first_lead + cluster_w > max_line_w {
                        rel_x = 0.0;
                        rel_y += row_h.max(font_size * 1.24) + 2.0;
                        row_h = 0.0;
                    } else if rel_x > 0.0 && preps[0].leading_space {
                        rel_x += space_w;
                    }

                    for w in preps.drain(..cluster_end) {
                        measured_words.push(MeasuredWord {
                            para: w.para,
                            sprite_chars: w.sprite_chars,
                            font_scale: w.font_scale,
                            start_ms: w.start_ms,
                            end_ms: w.end_ms,
                            rel_x,
                            rel_y,
                            width: w.width,
                            height: w.height,
                        });
                        row_h = row_h.max(w.height);
                        rel_x += w.width + if w.trailing_space { space_w } else { 0.0 };
                    }
                }

                content_h = if measured_words.is_empty() {
                    font_size * 1.24
                } else {
                    rel_y + row_h.max(font_size * 1.24)
                };
            }

            let mut roman_para = None;
            let mut roman_rel_y = 0.0f32;
            let mut roman_height = 0.0f32;
            if romanization {
                if let Some(rom) = &line.romanized {
                    let (rom_txt, rom_shaping) = theme::safe_text(rom);
                    let rp = P::with_text(Text {
                        content: rom_txt.as_str(),
                        bounds: Size::new(max_line_w, f32::INFINITY),
                        size: Pixels(ROMAN_FONT_SIZE),
                        line_height: LineHeight::Relative(1.25),
                        font: roman_font,
                        align_x: TextAlignment::Left,
                        align_y: alignment::Vertical::Top,
                        shaping: rom_shaping,
                        wrapping: Wrapping::WordOrGlyph,
                    });
                    roman_height = rp.min_height().max(18.0);
                    roman_rel_y = content_h + 4.0;
                    content_h = roman_rel_y + roman_height;
                    roman_para = Some(rp);
                }
            }

            cursor_y = base_y + content_h;

            let (gap_interlude_y, gap_next_start_ms) = if !is_plain {
                if let Some(next_line) = doc.lines.get(idx + 1) {
                    let prev_end = line.end_ms.max(line.start_ms + 1500);
                    if next_line.start_ms > prev_end && next_line.start_ms - prev_end >= 4000 {
                        let dot_y = cursor_y + 18.0;
                        cursor_y += 48.0;
                        (Some(dot_y), next_line.start_ms)
                    } else {
                        (None, 0)
                    }
                } else {
                    (None, 0)
                }
            } else {
                (None, 0)
            };

            self.lines.push(MeasuredLine {
                start_ms: line.start_ms,
                end_ms: line.end_ms,
                is_background: line.is_background,
                base_y,
                height: content_h,
                words: measured_words,
                plain_para,
                roman_para,
                roman_rel_y,
                roman_height,
                gap_interlude_y,
                gap_next_start_ms,
            });
        }

        self.total_height = cursor_y + bottom_spacer;
    }

    fn step_physics(&mut self, doc: &LyricsDocument, pos_ms: u64, resync_gen: u64, viewport_h: f32) {
        self.last_viewport_h = viewport_h.max(180.0);
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_frame)
            .as_secs_f32()
            .min(0.05);
        self.last_frame = now;

        if resync_gen != self.last_resync_gen {
            self.manual_until = None;
            self.last_resync_gen = resync_gen;
        }

        let active_idx = doc.active_line_index(pos_ms);
        let max_scroll = (self.total_height - self.last_viewport_h).max(0.0);
        let auto_target =
            target_scroll_for_line(&self.lines, active_idx, self.last_viewport_h, max_scroll);
        let manual_active = self.manual_until.map(|t| now < t).unwrap_or(false);

        if self.line_scroll_y.len() != self.lines.len() {
            self.line_scroll_y.resize(self.lines.len(), auto_target);
        }
        if self.line_focus.len() != self.lines.len() {
            self.line_focus.resize(self.lines.len(), 0.0);
        }

        if manual_active {
            let target = self.manual_scroll_y.clamp(0.0, max_scroll);
            let k = 1.0 - (-dt * 16.0).exp();
            for sy in &mut self.line_scroll_y {
                *sy += (target - *sy) * k;
            }
        } else {
            // Apple Music staggered wave scroll: each line springs with distance-based lag.
            for (i, sy) in self.line_scroll_y.iter_mut().enumerate() {
                let rate = match active_idx {
                    Some(a) if i >= a => 8.4 / (1.0 + (i - a) as f32 * 0.24),
                    Some(a) => 9.2 / (1.0 + (a - i) as f32 * 0.16),
                    None => 8.4 / (1.0 + i as f32 * 0.20),
                };
                let k = 1.0 - (-dt * rate).exp();
                let diff = auto_target - *sy;
                if diff.abs() < 0.25 {
                    *sy = auto_target;
                } else {
                    *sy += diff * k;
                }
            }
            self.manual_scroll_y = self
                .line_scroll_y
                .get(active_idx.unwrap_or(0))
                .copied()
                .unwrap_or(auto_target);
        }

        let focus_k = 1.0 - (-dt * 10.5).exp();
        for (i, focus) in self.line_focus.iter_mut().enumerate() {
            let target = if doc.sync_level != SyncLevel::Plain && active_idx == Some(i) {
                1.0
            } else {
                0.0
            };
            let diff = target - *focus;
            if diff.abs() < 0.002 {
                *focus = target;
            } else {
                *focus += diff * focus_k;
            }
        }
    }

    fn hit_test_line(&self, bounds: Rectangle, cursor_pos: Point) -> Option<usize> {
        if !bounds.contains(cursor_pos) {
            return None;
        }
        for (idx, line) in self.lines.iter().enumerate() {
            let sy = self.line_scroll_y.get(idx).copied().unwrap_or(0.0);
            let top = bounds.y + line.base_y - sy - 8.0;
            let bottom = top + line.height + 16.0;
            if cursor_pos.y >= top && cursor_pos.y <= bottom {
                return Some(idx);
            }
        }
        None
    }
}

impl<'a, Renderer> Widget<Message, Theme, Renderer> for AppleLyricsWidget<'a>
where
    Renderer:
        text::Renderer<Font = Font> + renderer::Renderer + adv_image::Renderer<Handle = ImageHandle>,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State<Renderer::Paragraph>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::<Renderer::Paragraph>::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let max_size = limits.max();
        let size = Size::new(
            if max_size.width.is_finite() {
                max_size.width
            } else {
                640.0
            },
            if max_size.height.is_finite() {
                max_size.height
            } else {
                520.0
            },
        );

        let state = tree.state.downcast_mut::<State<Renderer::Paragraph>>();
        state.ensure_layout(
            self.doc,
            size.width,
            self.romanization,
            self.pos_ms,
            size.height,
            renderer,
        );
        state.step_physics(self.doc, self.pos_ms, self.resync_gen, size.height);

        layout::Node::new(size)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State<Renderer::Paragraph>>();
        let bounds = layout.bounds();

        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let next_hover = cursor
                    .position_in(bounds)
                    .and_then(|_| cursor.position().and_then(|p| state.hit_test_line(bounds, p)));
                if next_hover != state.hovered_line {
                    state.hovered_line = next_hover;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                if state.hovered_line.is_some() {
                    state.hovered_line = None;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if !cursor.is_over(bounds) {
                    return;
                }
                let dy = match *delta {
                    mouse::ScrollDelta::Lines { y, .. } => -y * 46.0,
                    mouse::ScrollDelta::Pixels { y, .. } => -y,
                };
                if dy.abs() < 0.01 {
                    return;
                }
                let max_scroll = (state.total_height - bounds.height).max(0.0);
                state.manual_scroll_y = (state.manual_scroll_y + dy).clamp(0.0, max_scroll);
                state.manual_until = Some(Instant::now() + Duration::from_secs(4));
                shell.publish(Message::LyricsManualScroll);
                shell.request_redraw();
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if self.doc.sync_level == SyncLevel::Plain {
                    return;
                }
                if let Some(pos) = cursor.position() {
                    if let Some(idx) = state.hit_test_line(bounds, pos) {
                        if let Some(line) = state.lines.get(idx) {
                            state.manual_until = None;
                            state.last_resync_gen = self.resync_gen;
                            shell.publish(Message::SeekAbsolute(line.start_ms as f64 / 1000.0));
                            shell.request_redraw();
                            shell.capture_event();
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if self.doc.sync_level == SyncLevel::Plain {
            return mouse::Interaction::default();
        }
        let state = tree.state.downcast_ref::<State<Renderer::Paragraph>>();
        if let Some(pos) = cursor.position() {
            if state.hit_test_line(layout.bounds(), pos).is_some() {
                return mouse::Interaction::Pointer;
            }
        }
        mouse::Interaction::default()
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State<Renderer::Paragraph>>();
        let bounds = layout.bounds();
        if bounds.width < 10.0 || bounds.height < 10.0 {
            return;
        }

        let is_plain = self.doc.sync_level == SyncLevel::Plain;
        let active_idx = self.doc.active_line_index(self.pos_ms);
        let interlude = self.doc.interlude_progress(self.pos_ms);

        renderer.with_layer(bounds, |renderer| {
            // 1. Optional intro interlude dots before line 0
            if active_idx.is_none() {
                if let (Some(progress), Some(intro_y)) = (interlude, state.intro_interlude_y) {
                    if self.pos_ms < state.intro_first_start_ms {
                        let sy = state.line_scroll_y.first().copied().unwrap_or(0.0);
                        let screen_y = bounds.y + intro_y - sy;
                        let fade = viewport_edge_fade(screen_y, 24.0, bounds);
                        if fade > 0.01 {
                            draw_interlude_dots(
                                renderer,
                                Point::new(bounds.x + LEFT_INSET, screen_y),
                                self.anim_time,
                                progress,
                                fade,
                                self.pal.accent,
                            );
                        }
                    }
                }
            }

            // 2. Render visible lyric lines + inline interlude gaps
            for (idx, line) in state.lines.iter().enumerate() {
                let sy = state.line_scroll_y.get(idx).copied().unwrap_or(0.0);
                let focus = state
                    .line_focus
                    .get(idx)
                    .copied()
                    .unwrap_or(if active_idx == Some(idx) { 1.0 } else { 0.0 })
                    .clamp(0.0, 1.0);
                let line_top = bounds.y + line.base_y - sy;

                // Inline post-verse interlude dots (only when this line was active or completed right before gap)
                if let (Some(progress), Some(gap_y)) = (interlude, line.gap_interlude_y) {
                    let prev_end = line.end_ms.max(line.start_ms + 1500);
                    if active_idx == Some(idx)
                        && self.pos_ms > prev_end
                        && self.pos_ms < line.gap_next_start_ms
                    {
                        let dot_screen_y = bounds.y + gap_y - sy;
                        let fade = viewport_edge_fade(dot_screen_y, 24.0, bounds);
                        if fade > 0.01 {
                            draw_interlude_dots(
                                renderer,
                                Point::new(bounds.x + LEFT_INSET, dot_screen_y),
                                self.anim_time,
                                progress,
                                fade,
                                self.pal.accent,
                            );
                        }
                    }
                }

                if line_top + line.height < bounds.y - 40.0 || line_top > bounds.y + bounds.height + 40.0
                {
                    continue;
                }

                let edge_fade = viewport_edge_fade(line_top, line.height, bounds);
                if edge_fade <= 0.01 {
                    continue;
                }

                let is_hovered = !is_plain && state.hovered_line == Some(idx);
                let is_active = !is_plain && active_idx == Some(idx);
                let inactive_alpha = if is_plain {
                    0.86
                } else if is_hovered {
                    0.66
                } else if line.is_background {
                    0.20
                } else if let Some(a_idx) = active_idx {
                    if idx < a_idx {
                        match a_idx - idx {
                            1 => 0.22,
                            2 => 0.17,
                            _ => 0.13,
                        }
                    } else {
                        match idx - a_idx {
                            1 => 0.30,
                            2 => 0.24,
                            3 => 0.19,
                            _ => 0.15,
                        }
                    }
                } else {
                    0.30
                };

                if is_plain {
                    if let Some(p) = &line.plain_para {
                        renderer.fill_paragraph(
                            p,
                            Point::new(bounds.x + LEFT_INSET, line_top),
                            Color::from_rgba(1.0, 1.0, 1.0, inactive_alpha * edge_fade),
                            bounds,
                        );
                    }
                } else if is_active || focus > 0.04 {
                    let sung_alpha =
                        (0.97 * focus + inactive_alpha * (1.0 - focus)).clamp(0.18, 1.0);
                    let unsung_alpha =
                        (0.38 * focus + inactive_alpha * (1.0 - focus)).clamp(0.16, 0.65);

                    for w in &line.words {
                        let wx = bounds.x + LEFT_INSET + w.rel_x;
                        let wy = line_top + w.rel_y;

                        if self.pos_ms >= w.start_ms && self.pos_ms < w.end_ms {
                            let dur = (w.end_ms.saturating_sub(w.start_ms)).max(1) as f32;
                            let p = ((self.pos_ms - w.start_ms) as f32 / dur).clamp(0.0, 1.0);
                            let dur_strength = smoothstep(420.0, 1000.0, dur);
                            let wipe_x = wx + (w.width + 4.0) * p - 1.0;
                            let lead_scale = (p * 5.0).clamp(0.0, 1.0);
                            let tail_settle = smoothstep(1.0, 0.82, p);

                            if !w.sprite_chars.is_empty() {
                                if let Some(atlas) = state.glyph_atlas.as_ref() {
                                    let word_w = w.width.max(1.0);

                                    // Pass 1: Real blurred letter-shape glow behind all letters of the word
                                    for sc in &w.sprite_chars {
                                        let Some(sprite) = atlas.get(sc.ch) else {
                                            continue;
                                        };
                                        let Some(glow) = &sprite.glow else {
                                            continue;
                                        };
                                        let gx = wx + sc.rel_x;
                                        let gw = sc.advance.max(1.0);
                                        let (gy, swell, glow_env) = letter_wave_state(
                                            p,
                                            wy,
                                            sc.rel_x,
                                            gx,
                                            gw,
                                            word_w,
                                            wipe_x,
                                            dur_strength,
                                            tail_settle,
                                            focus,
                                        );
                                        let ch_glow = glow_env * edge_fade;
                                        if ch_glow <= 0.015 {
                                            continue;
                                        }

                                        let rect = scaled_sprite_rect(
                                            gx,
                                            gy + atlas.baseline_y * w.font_scale,
                                            gx + gw * 0.5,
                                            gy + w.height * 0.54,
                                            glow.offset_x,
                                            glow.offset_y,
                                            glow.width,
                                            glow.height,
                                            w.font_scale,
                                            swell,
                                        );
                                        let glow_clip = Rectangle::new(
                                            Point::new(bounds.x, bounds.y),
                                            Size::new(
                                                ((wipe_x + 14.0) - bounds.x)
                                                    .clamp(0.0, bounds.width),
                                                bounds.height,
                                            ),
                                        );
                                        if glow_clip.width > 0.5 && glow_clip.height > 0.5 {
                                            renderer.draw_image(
                                                AdvImage::new(glow.handle.clone())
                                                    .filter_method(FilterMethod::Linear)
                                                    .opacity((0.58 * ch_glow).clamp(0.0, 0.65))
                                                    .snap(false),
                                                rect,
                                                glow_clip,
                                            );
                                        }
                                    }

                                    // Pass 2: 2x-supersampled subpixel crisp glyphs with feathered liquid wipe
                                    for sc in &w.sprite_chars {
                                        let Some(sprite) = atlas.get(sc.ch) else {
                                            continue;
                                        };
                                        if sprite.width <= 0.0 || sprite.height <= 0.0 {
                                            continue;
                                        }
                                        let gx = wx + sc.rel_x;
                                        let gw = sc.advance.max(1.0);
                                        let (gy, swell, _) = letter_wave_state(
                                            p,
                                            wy,
                                            sc.rel_x,
                                            gx,
                                            gw,
                                            word_w,
                                            wipe_x,
                                            dur_strength,
                                            tail_settle,
                                            focus,
                                        );
                                        let rect = scaled_sprite_rect(
                                            gx,
                                            gy + atlas.baseline_y * w.font_scale,
                                            gx + gw * 0.5,
                                            gy + w.height * 0.54,
                                            sprite.offset_x,
                                            sprite.offset_y,
                                            sprite.width,
                                            sprite.height,
                                            w.font_scale,
                                            swell,
                                        );

                                        if wipe_x - 2.0 * lead_scale >= gx + gw + 2.0 {
                                            renderer.draw_image(
                                                AdvImage::new(sprite.crisp.clone())
                                                    .filter_method(FilterMethod::Linear)
                                                    .opacity(sung_alpha * edge_fade)
                                                    .snap(false),
                                                rect,
                                                bounds,
                                            );
                                        } else if wipe_x + 18.0 * lead_scale <= gx - 1.0 {
                                            renderer.draw_image(
                                                AdvImage::new(sprite.crisp.clone())
                                                    .filter_method(FilterMethod::Linear)
                                                    .opacity(unsung_alpha * edge_fade)
                                                    .snap(false),
                                                rect,
                                                bounds,
                                            );
                                        } else {
                                            draw_sprite_wipe(
                                                renderer,
                                                &sprite.crisp,
                                                rect,
                                                gx - 4.0,
                                                gx + gw + 4.0,
                                                wipe_x,
                                                lead_scale,
                                                sung_alpha,
                                                unsung_alpha,
                                                focus,
                                                edge_fade,
                                                bounds,
                                            );
                                        }
                                    }
                                }
                            } else if let Some(para) = &w.para {
                                let glow_env =
                                    smoothstep(0.0, 0.22, p) * smoothstep(1.0, 0.72, p);
                                let base_rise = smoothstep(0.0, 1.0, p) * WORD_RISE_PX;
                                let held_swell = dur_strength * glow_env * 1.4;
                                let fb_wy = wy - (base_rise + held_swell) * focus;
                                draw_feather_wipe(
                                    renderer,
                                    para,
                                    wx,
                                    fb_wy,
                                    (wx - 2.0).floor(),
                                    wx + w.width + 3.0,
                                    w.height,
                                    wipe_x,
                                    lead_scale,
                                    sung_alpha,
                                    unsung_alpha,
                                    focus,
                                    edge_fade,
                                    bounds,
                                );
                            }
                        } else if self.pos_ms >= w.end_ms {
                            let adj_y = wy - WORD_RISE_PX * focus;
                            let alpha = sung_alpha * edge_fade;
                            draw_static_word(
                                renderer,
                                state.glyph_atlas.as_ref(),
                                w,
                                wx,
                                adj_y,
                                alpha,
                                bounds,
                            );
                        } else {
                            let alpha = unsung_alpha * edge_fade;
                            draw_static_word(
                                renderer,
                                state.glyph_atlas.as_ref(),
                                w,
                                wx,
                                wy,
                                alpha,
                                bounds,
                            );
                        }
                    }
                } else {
                    let alpha = inactive_alpha * edge_fade;
                    for w in &line.words {
                        draw_static_word(
                            renderer,
                            state.glyph_atlas.as_ref(),
                            w,
                            bounds.x + LEFT_INSET + w.rel_x,
                            line_top + w.rel_y,
                            alpha,
                            bounds,
                        );
                    }
                }

                if let Some(rp) = &line.roman_para {
                    let rom_alpha = (inactive_alpha * (1.0 - focus)
                        + 0.78 * focus
                        + if is_hovered { 0.14 } else { 0.0 })
                    .clamp(0.14, 0.85)
                        * edge_fade;
                    let rom_top = line_top + line.roman_rel_y;
                    let _ = line.roman_height;
                    renderer.fill_paragraph(
                        rp,
                        Point::new(bounds.x + LEFT_INSET, rom_top),
                        Color::from_rgba(1.0, 1.0, 1.0, rom_alpha),
                        bounds,
                    );
                }
            }
        });
    }
}

const WIPE_FEATHER_PASSES: [(f32, f32); 7] = [
    (18.0, 0.09),
    (13.0, 0.13),
    (9.0, 0.18),
    (5.5, 0.25),
    (2.5, 0.38),
    (0.0, 0.56),
    (-2.0, -1.0),
];

#[allow(clippy::too_many_arguments)]
fn letter_wave_state(
    p: f32,
    wy: f32,
    rel_x: f32,
    gx: f32,
    gw: f32,
    word_w: f32,
    wipe_x: f32,
    dur_strength: f32,
    tail_settle: f32,
    focus: f32,
) -> (f32, f32, f32) {
    let ch_norm = ((rel_x + gw * 0.5) / word_w).clamp(0.0, 1.0);
    let ch_fill = ((wipe_x - gx) / gw).clamp(0.0, 1.0);
    let ch_base_rise = smoothstep(0.0, 1.0, ch_fill) * WORD_RISE_PX;
    let ch_onset = smoothstep(0.0, 0.85, ch_fill);
    let ch_dist = (p - (ch_norm * 0.78 + 0.12)).abs();
    let ch_crest = smoothstep(0.45, 0.0, ch_dist) * ch_onset * tail_settle;
    let gy = wy - (ch_base_rise + ch_crest * 2.2 * dur_strength) * focus;
    let swell = 1.0 + 0.065 * ch_crest * dur_strength * focus;
    let glow_env = (ch_crest.max(ch_onset * tail_settle * 0.38)) * dur_strength * focus;
    (gy, swell, glow_env)
}

#[allow(clippy::too_many_arguments)]
fn scaled_sprite_rect(
    origin_x: f32,
    baseline_y: f32,
    cx: f32,
    cy: f32,
    off_x: f32,
    off_y: f32,
    w: f32,
    h: f32,
    base_scale: f32,
    swell: f32,
) -> Rectangle {
    let dx0 = origin_x + off_x * base_scale - cx;
    let dy0 = baseline_y + off_y * base_scale - cy;
    Rectangle::new(
        Point::new(cx + dx0 * swell, cy + dy0 * swell),
        Size::new(w * base_scale * swell, h * base_scale * swell),
    )
}

fn draw_static_word<Renderer>(
    renderer: &mut Renderer,
    atlas: Option<&GlyphSpriteAtlas>,
    w: &MeasuredWord<Renderer::Paragraph>,
    wx: f32,
    wy: f32,
    alpha: f32,
    bounds: Rectangle,
) where
    Renderer: text::Renderer<Font = Font> + adv_image::Renderer<Handle = ImageHandle>,
{
    if alpha <= 0.005 {
        return;
    }
    if !w.sprite_chars.is_empty() {
        if let Some(atlas) = atlas {
            for sc in &w.sprite_chars {
                let Some(sprite) = atlas.get(sc.ch) else {
                    continue;
                };
                if sprite.width <= 0.0 || sprite.height <= 0.0 {
                    continue;
                }
                let gx = wx + sc.rel_x;
                let rect = Rectangle::new(
                    Point::new(
                        gx + sprite.offset_x * w.font_scale,
                        wy + atlas.baseline_y * w.font_scale + sprite.offset_y * w.font_scale,
                    ),
                    Size::new(sprite.width * w.font_scale, sprite.height * w.font_scale),
                );
                renderer.draw_image(
                    AdvImage::new(sprite.crisp.clone())
                        .filter_method(FilterMethod::Linear)
                        .opacity(alpha)
                        .snap(false),
                    rect,
                    bounds,
                );
            }
            return;
        }
    }
    if let Some(p) = &w.para {
        renderer.fill_paragraph(
            p,
            Point::new(wx, wy),
            Color::from_rgba(1.0, 1.0, 1.0, alpha),
            bounds,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_sprite_wipe<Renderer: adv_image::Renderer<Handle = ImageHandle>>(
    renderer: &mut Renderer,
    handle: &ImageHandle,
    rect: Rectangle,
    clip_left: f32,
    clip_max_right: f32,
    wipe_x: f32,
    lead_scale: f32,
    sung_alpha: f32,
    unsung_alpha: f32,
    focus: f32,
    edge_fade: f32,
    bounds: Rectangle,
) {
    renderer.draw_image(
        AdvImage::new(handle.clone())
            .filter_method(FilterMethod::Linear)
            .opacity(unsung_alpha * edge_fade)
            .snap(false),
        rect,
        bounds,
    );

    let clip_top = rect.y - 2.0;
    let clip_h = rect.height + 4.0;
    for (offset, base_a) in WIPE_FEATHER_PASSES {
        let pass_alpha = if base_a < 0.0 {
            sung_alpha * edge_fade
        } else {
            base_a * focus * edge_fade
        };
        if pass_alpha <= 0.01 {
            continue;
        }
        let clip_right = (wipe_x + offset * lead_scale).min(clip_max_right);
        let raw_w = clip_right - clip_left;
        if raw_w <= 0.5 {
            continue;
        }
        let strip = Rectangle::new(Point::new(clip_left, clip_top), Size::new(raw_w, clip_h));
        if let Some(clipped) = strip.intersection(&bounds) {
            if clipped.width > 0.5 && clipped.height > 0.5 {
                renderer.draw_image(
                    AdvImage::new(handle.clone())
                        .filter_method(FilterMethod::Linear)
                        .opacity(pass_alpha)
                        .snap(false),
                    rect,
                    clipped,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_feather_wipe<Renderer: text::Renderer<Font = Font>>(
    renderer: &mut Renderer,
    para: &Renderer::Paragraph,
    px: f32,
    py: f32,
    clip_left: f32,
    clip_max_right: f32,
    height: f32,
    wipe_x: f32,
    lead_scale: f32,
    sung_alpha: f32,
    unsung_alpha: f32,
    focus: f32,
    edge_fade: f32,
    bounds: Rectangle,
) {
    renderer.fill_paragraph(
        para,
        Point::new(px, py),
        Color::from_rgba(1.0, 1.0, 1.0, unsung_alpha * edge_fade),
        bounds,
    );

    let clip_top = py - 4.0;
    let clip_h = height + 8.0;
    for (offset, base_a) in WIPE_FEATHER_PASSES {
        let pass_alpha = if base_a < 0.0 {
            sung_alpha * edge_fade
        } else {
            base_a * focus * edge_fade
        };
        if pass_alpha <= 0.01 {
            continue;
        }
        let clip_right = (wipe_x + offset * lead_scale).min(clip_max_right);
        let raw_w = clip_right - clip_left;
        if raw_w <= 0.5 {
            continue;
        }
        let strip = Rectangle::new(Point::new(clip_left, clip_top), Size::new(raw_w, clip_h));
        if let Some(clipped) = strip.intersection(&bounds) {
            if clipped.width > 0.5 && clipped.height > 0.5 {
                renderer.fill_paragraph(
                    para,
                    Point::new(px, py),
                    Color::from_rgba(1.0, 1.0, 1.0, pass_alpha),
                    clipped,
                );
            }
        }
    }
}

fn draw_interlude_dots<Renderer: renderer::Renderer>(
    renderer: &mut Renderer,
    origin: Point,
    anim_time: f32,
    progress: f32,
    edge_fade: f32,
    accent: Color,
) {
    let phase = anim_time * 3.4;
    let p = progress.clamp(0.0, 1.0);
    for idx in 0..3 {
        let wave = ((phase - idx as f32 * 0.85).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
        let stage = (p * 3.0 - idx as f32).clamp(0.28, 1.0);
        let d = 7.5 + 6.0 * wave * stage;
        let alpha = (0.35 + 0.60 * stage * (0.65 + 0.35 * wave)).clamp(0.25, 0.96) * edge_fade;
        let col = if p > 0.72 {
            Color::from_rgba(
                0.86 + accent.r * 0.14,
                0.86 + accent.g * 0.14,
                0.86 + accent.b * 0.14,
                alpha,
            )
        } else {
            Color::from_rgba(1.0, 1.0, 1.0, alpha)
        };
        let cx = origin.x + idx as f32 * 26.0 + (16.0 - d) * 0.5;
        let cy = origin.y + (16.0 - d) * 0.5;
        renderer.fill_quad(
            Quad {
                bounds: Rectangle::new(Point::new(cx, cy), Size::new(d, d)),
                border: Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
                shadow: Shadow {
                    color: Color::from_rgba(1.0, 1.0, 1.0, alpha * 0.40),
                    offset: Vector::ZERO,
                    blur_radius: 10.0,
                },
                snap: false,
            },
            Background::Color(col),
        );
    }
}

fn viewport_edge_fade(item_top: f32, item_height: f32, bounds: Rectangle) -> f32 {
    if bounds.height <= 40.0 {
        return 1.0;
    }
    let center_rel = ((item_top + item_height * 0.5) - bounds.y) / bounds.height;
    let fade_zone = 0.20;
    let top_t = smoothstep(0.02, fade_zone, center_rel);
    let bottom_t = smoothstep(0.98, 1.0 - fade_zone, center_rel);
    (top_t * bottom_t).clamp(0.0, 1.0)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn target_scroll_for_line<P>(
    lines: &[MeasuredLine<P>],
    active_idx: Option<usize>,
    viewport_h: f32,
    max_scroll: f32,
) -> f32 {
    let Some(idx) = active_idx.and_then(|i| lines.get(i).map(|l| (i, l))) else {
        return 0.0;
    };
    let line = idx.1;
    let center = line.base_y + line.height * 0.5;
    (center - viewport_h * 0.39).clamp(0.0, max_scroll)
}

fn measure_space_width<P: Paragraph<Font = Font>>(font: Font, size: f32) -> f32 {
    let p_ab = P::with_text(Text {
        content: "ab",
        bounds: Size::new(500.0, 200.0),
        size: Pixels(size),
        line_height: LineHeight::Relative(1.24),
        font,
        align_x: TextAlignment::Left,
        align_y: alignment::Vertical::Top,
        shaping: text::Shaping::Basic,
        wrapping: Wrapping::None,
    });
    let p_a_b = P::with_text(Text {
        content: "a b",
        bounds: Size::new(500.0, 200.0),
        size: Pixels(size),
        line_height: LineHeight::Relative(1.24),
        font,
        align_x: TextAlignment::Left,
        align_y: alignment::Vertical::Top,
        shaping: text::Shaping::Basic,
        wrapping: Wrapping::None,
    });
    (p_a_b.min_width() - p_ab.min_width()).max(size * 0.25)
}

fn compute_layout_key(
    doc: &LyricsDocument,
    width_px: u32,
    viewport_h_bucket: u32,
    romanization: bool,
) -> LayoutKey {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    doc.provider.hash(&mut h);
    for l in &doc.lines {
        l.start_ms.hash(&mut h);
        l.text.hash(&mut h);
        l.words.len().hash(&mut h);
    }
    LayoutKey {
        line_count: doc.lines.len(),
        first_start_ms: doc.lines.first().map(|l| l.start_ms).unwrap_or(0),
        content_hash: h.finish(),
        width_px,
        viewport_h_bucket,
        romanization,
        sync_is_plain: doc.sync_level == SyncLevel::Plain,
    }
}

fn synthesize_line_words(line: &LyricLine, next_start_ms: Option<u64>) -> Vec<LyricWord> {
    let cleaned = theme::strip_astral_emoji(&line.text);
    if cleaned.trim().is_empty() {
        return Vec::new();
    }

    let next_cap = next_start_ms
        .map(|ns| ns.saturating_sub(120))
        .unwrap_or(line.end_ms);
    let end_ms = line.end_ms.min(next_cap).max(line.start_ms + 350);
    let total_dur = end_ms.saturating_sub(line.start_ms).max(300) as f64;

    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut seen_non_space = false;
    for ch in cleaned.chars() {
        if ch.is_whitespace() {
            cur.push(ch);
        } else {
            if seen_non_space && cur.ends_with(char::is_whitespace) {
                tokens.push(std::mem::take(&mut cur));
            }
            cur.push(ch);
            seen_non_space = true;
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    let total_weight: f64 = tokens
        .iter()
        .map(|t| (t.trim().chars().count().max(1) as f64) + 0.5)
        .sum::<f64>()
        .max(1.0);

    let mut out = Vec::with_capacity(tokens.len());
    let mut acc = 0.0f64;
    for tok in tokens {
        let w = (tok.trim().chars().count().max(1) as f64) + 0.5;
        let w_start = line.start_ms + ((acc / total_weight) * total_dur).round() as u64;
        acc += w;
        let w_end = line.start_ms + ((acc / total_weight) * total_dur).round() as u64;
        out.push(LyricWord {
            start_ms: w_start,
            end_ms: w_end.max(w_start + 80),
            text: tok,
        });
    }
    out
}
