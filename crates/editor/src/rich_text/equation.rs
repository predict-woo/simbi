//! Equations and footnote marks in a line of text.

use crate::model::BlockId;
use crate::rich_text::math;
use crate::rich_text::runs::TextSpec;
use crate::rich_text::text::RichTextElement;
use crate::theme;
use crate::theme::Theme;
use gpui::*;
use std::rc::Rc;

/// A display equation's box is `vertical-align: middle`: its centre sits this
/// far (in em of the paragraph font) above the baseline. An inline one's
/// own baseline is the text's (`inline_box`).
pub(super) const EQ_MIDDLE: f32 = 0.375;

/// An equation's box inside its line. Coordinates are relative to the
/// box's left edge and vertical centre.
pub(crate) struct EqGeom {
    /// Byte offset of its U+FFFC.
    pub(super) ix: usize,
    pub(super) display: bool,
    /// Advance in the line (`.editor-kit-equation-block`, padding 0 1px).
    pub(super) adv: f32,
    /// What the row makes room for, top and bottom (a `transform: scale` shrink keeps it).
    pub(super) box_y: [f32; 2],
    /// The view: x, y, w, h (radius 4, hover / selected backgrounds).
    pub(super) view: [f32; 4],
    /// Empty or invalid: `.placeholder` background.
    pub(super) placeholder: bool,
    /// Buttons sit relative to the top of the line box instead of the
    /// equation middle: the row extents they need there (top, bottom).
    pub(super) ext: Option<[f32; 2]>,
    pub(super) body: EqBody,
}

pub(super) enum EqBody {
    /// Baseline origins of the formula and its `\tag`.
    Math { math: Rc<math::Math>, at: [f32; 2], tag_at: Option<[f32; 2]> },
    /// Add LaTeX Equation / Invalid equation (with the warning icon's top-left).
    Text { line: ShapedLine, at: [f32; 2], icon: Option<[f32; 2]> },
    /// A footnote reference: its id, smaller, painted from (x, top) in a `h` tall line box.
    Note { line: ShapedLine, font: Font, at: [f32; 3] },
}

pub(super) enum ObjSrc {
    Eq(String),
    Note(String),
}

/// A footnote reference `[^id]`: the id as a superscript (.75em, baseline
/// raised .33em) in the link colour, 1px either side.
pub(super) fn note_geom(ix: usize, id: &str, spec: &TextSpec, window: &mut Window) -> EqGeom {
    let (fs, lh) = (spec.size, spec.line_height);
    let font = Font {
        family: theme::UI_FONT.into(),
        features: FontFeatures::default(),
        fallbacks: Some(FontFallbacks::from_fonts(vec!["PingFang SC".into()])),
        weight: spec.weight,
        style: FontStyle::Normal,
    };
    let id: String = id.chars().take(40).collect();
    let run = TextRun {
        len: id.len(),
        font: font.clone(),
        color: Theme::link(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(id.into(), px(0.75 * fs), &[run], None);
    let w = f32::from(line.width) + 2.;
    let (top, h) = (lh / 2. - 0.69 * fs, 0.9 * fs);
    EqGeom {
        ix,
        display: false,
        adv: w,
        box_y: [0., lh],
        view: [0., top.max(0.), w, h],
        placeholder: false,
        ext: Some([0., lh]),
        body: EqBody::Note { line, font, at: [1., top, h] },
    }
}

/// The text an equation is set in.
pub(super) struct EqPlace {
    /// Its font size.
    pub(super) fs: f32,
    pub(super) caption: bool,
    pub(super) row_w: f32,
    pub(super) color: Hsla,
}

/// `eqno`: how many numbered equations came before.
pub(super) fn eq_geom(ix: usize, src: &str, place: &EqPlace, eqno: u32, window: &mut Window) -> EqGeom {
    let &EqPlace { fs, caption, row_w, color } = place;
    let display = math::is_block(src);
    // Sized to the words around it: `FONT_PX` is for body text at the theme's own size.
    let k = fs / theme::BODY_SIZE;
    let mpx = math::FONT_PX * k;
    let parsed = if src.trim().is_empty() { None } else { Some(math::layout(src, display, mpx, color, eqno, window)) };
    let Some(Some(m)) = parsed else {
        // `.equation-block-placeholder` / `-error-placeholder`: 14px/20px,
        // padding 3px 8px; the error text has margin-left 4 after the icon.
        let error = parsed.is_some();
        let (label, tc) =
            if error { ("Invalid equation", Theme::text()) } else { ("Add LaTeX equation", Theme::text_caption()) };
        let font = Font {
            family: theme::UI_FONT.into(),
            features: FontFeatures::default(),
            fallbacks: Some(FontFallbacks::from_fonts(vec!["PingFang SC".into()])),
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        };
        let run =
            TextRun { len: label.len(), font, color: tc, background_color: None, underline: None, strikethrough: None };
        let line = window.text_system().shape_line(label.into(), px(14.), &[run], None);
        let (asc, desc) = (f32::from(line.ascent), f32::from(line.descent));
        let icon_w = if error { 14. + 4. } else { 0. };
        let view_w = 2. + 8. + icon_w + f32::from(line.width) + 8. + 2.;
        let top = -13.;
        let baseline = top + 3. + (20. - asc - desc) / 2. + asc;
        return EqGeom {
            ix,
            display,
            adv: (view_w + 2.).min(row_w),
            box_y: [-13., 13.],
            view: [1., top, view_w, 26.],
            placeholder: true,
            ext: None,
            body: EqBody::Text {
                line,
                at: [1. + 2. + 8. + icon_w, baseline],
                icon: error.then_some([1. + 2. + 8., top + 3. + 3.]),
            },
        };
    };
    if display {
        // `.katex-display { margin: 1em 0 }` at the view's 15px, content padding-bottom 3.
        let tag_w = m.tag.as_ref().map_or(0., |t| t.width);
        let r = row_w - 4.;
        let a = m.width + tag_w;
        let squeeze = m.tag.is_some() && r < a + tag_w;
        let d = (r / (a.max(m.width) + 1.)).min(1.);
        let view_h = 15. + m.ascent + m.depth + 15. + 3.;
        let top = -view_h / 2.;
        if d >= 1. && !squeeze {
            let base = top + 15. + m.ascent;
            return EqGeom {
                ix,
                display,
                adv: row_w,
                box_y: [-view_h / 2., view_h / 2.],
                view: [1., top, row_w - 2., view_h],
                placeholder: false,
                ext: None,
                body: EqBody::Math {
                    at: [3. + (row_w - 6. - m.width) / 2., base],
                    tag_at: m.tag.as_ref().map(|t| [row_w - 3. - t.width, base]),
                    math: m,
                },
            };
        }
        // `.overflow-numbering`: the tag follows the formula and the view
        // shrinks to fit, scaled about its left centre.
        let sm =
            if d < 1. { math::layout(src, true, mpx * d, color, eqno, window).unwrap_or(m.clone()) } else { m.clone() };
        let view_w = a + 4.;
        let base = (top + 15. + m.ascent) * d;
        return EqGeom {
            ix,
            display,
            adv: row_w,
            box_y: [-view_h / 2., view_h / 2.],
            view: [1., top * d, view_w * d, view_h * d],
            placeholder: false,
            ext: None,
            body: EqBody::Math {
                at: [1. + 2. * d, base],
                tag_at: sm.tag.as_ref().map(|_| [1. + 2. * d + sm.width, base]),
                math: sm,
            },
        };
    }
    // Inline: `.editor-kit-equation-view { padding: 0 2px; min-width: 16px }`.
    let view_w = (m.width + 4.).max(16.);
    let (base, [top, bottom]) = inline_box(m.ascent, m.depth, fs, k);
    let d = ((row_w - 4.) / (m.width + 1.)).min(1.);
    let (math, d) =
        if d < 1. { (math::layout(src, false, mpx * d, color, eqno, window).unwrap_or(m), d) } else { (m, 1.) };
    EqGeom {
        ix,
        display,
        adv: (view_w + 2.).min(row_w),
        box_y: if caption { [0., 0.] } else { [top, bottom] },
        view: [1., base + (top - base) * d, view_w * d, (bottom - top) * d],
        placeholder: false,
        ext: None,
        body: EqBody::Math { at: [1. + 2. * d, base], tag_at: None, math },
    }
}

/// An inline formula's baseline and its box's top and bottom, from the point `EQ_MIDDLE` places: the
/// baseline is the text's, as KaTeX sets it (a box centred on that point held the formula 2.5px
/// above the words). The katex strut is at least 16.48 / 6.59 around it (not grown with a heading's
/// words: its line has the room already).
fn inline_box(ascent: f32, depth: f32, fs: f32, k: f32) -> (f32, [f32; 2]) {
    let base = EQ_MIDDLE * fs;
    let strut = k.min(1.);
    (base, [base - ascent.max(16.48 * strut), base + depth.max(6.59 * strut)])
}

/// Shaped in place of an equation's U+FFFC: same UTF-8 length, a glyph of
/// the text font (so the line's ascent is unchanged).
pub(super) const EQ_STAND_IN: &str = "\u{2013}";

pub(crate) struct PlacedEq {
    /// Box left edge, vertical centre.
    pub(super) origin: Point<Pixels>,
    pub(super) view: Bounds<Pixels>,
    pub(super) hitbox: Hitbox,
    pub(super) geom: Rc<EqGeom>,
}

thread_local! {
    /// The equation under a pressed mouse button (`:active`).
    static EQ_PRESSED: std::cell::Cell<Option<(BlockId, usize)>> = const { std::cell::Cell::new(None) };
}

impl RichTextElement {
    pub(super) fn pressed(&self, ix: usize) -> bool {
        !self.inert && EQ_PRESSED.get() == Some((self.id, ix))
    }

    pub(super) fn hovered(&self, eq: &PlacedEq, window: &Window) -> bool {
        !self.inert && eq.hitbox.is_hovered(window)
    }

    pub(super) fn paint_note(&self, eq: &PlacedEq, window: &mut Window, cx: &mut App) {
        let EqBody::Note { line, font, at } = &eq.geom.body else { return };
        let ix = eq.geom.ix;
        if self.selection.iter().chain(&self.secondary).any(|s| s.start <= ix && ix + 3 <= s.end) {
            window.paint_quad(fill(eq.view, Theme::selection()));
        }
        let color = if self.hovered(eq, window) { Theme::link_hover() } else { Theme::link() };
        let run = TextRun {
            len: line.text.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(line.text.clone(), line.font_size, &[run], None);
        let o = eq.origin;
        let _ = line.paint(point(o.x + px(at[0]), o.y + px(at[1])), px(at[2]), TextAlign::Left, None, window, cx);
    }

    /// Pointer cursor, hover and `:active` repaints for equation views.
    pub(super) fn listen_equations(&self, placed: &[PlacedEq], window: &mut Window) {
        if placed.is_empty() || self.inert {
            return;
        }
        let id = self.id;
        let hits: Vec<(Hitbox, usize, bool)> =
            placed.iter().map(|e| (e.hitbox.clone(), e.geom.ix, e.hitbox.is_hovered(window))).collect();
        // Links (an @Document, a footnote) point; controls (a button not disabled, a file or reminder chip) take the control
        // cursor; a formula keeps the arrow over the text's I-beam.
        for e in placed {
            let cursor = match &e.geom.body {
                EqBody::Note { .. } => CursorStyle::PointingHand,
                _ => CursorStyle::Arrow,
            };
            window.set_cursor_style(cursor, &e.hitbox);
        }
        let hs = hits.clone();
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, _| {
            if phase == DispatchPhase::Bubble && hs.iter().any(|(h, _, was)| h.is_hovered(window) != *was) {
                window.refresh();
            }
        });
        let hs = hits.clone();
        window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, _| {
            if phase == DispatchPhase::Capture
                && ev.button == MouseButton::Left
                && let Some((_, ix, _)) = hs.iter().find(|(h, _, _)| h.is_hovered(window))
            {
                EQ_PRESSED.set(Some((id, *ix)));
                window.refresh();
            }
        });
        window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _| {
            if phase == DispatchPhase::Capture && EQ_PRESSED.get().is_some_and(|(b, _)| b == id) {
                EQ_PRESSED.set(None);
                window.refresh();
            }
        });
    }
}

#[cfg(test)]
mod equation_tests {
    use super::{EQ_MIDDLE, inline_box};

    /// a formula's baseline is the line's whatever its shape and the text's size, and one no
    /// taller than the strut leaves a 26px line of 16px text as high as it is.
    #[test]
    fn inline_formulas_sit_on_the_texts_baseline() {
        for fs in [12., 16., 20., 30.] {
            for (asc, depth) in [(12.5, 0.), (8., 3.), (24., 14.), (0., 0.)] {
                let (base, [top, bottom]) = inline_box(asc, depth, fs, 1.);
                assert_eq!(base - EQ_MIDDLE * fs, 0.);
                assert!(base - top >= asc && bottom - base >= depth, "the formula is inside its box");
            }
        }
        let (base, [top, bottom]) = inline_box(12.5, 0., 16., 1.);
        let line = (26. - 15.2 - 4.) / 2. + 15.2;
        assert!(line + (top - base) >= 0. && line + (bottom - base) <= 26.);
    }
}
