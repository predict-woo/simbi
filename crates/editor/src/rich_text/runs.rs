//! The faces, colours and marks of a text's runs.

use crate::fonts::{CJK_PUNCT_FONT, is_cjk_punct};
use crate::links::note_target;
use crate::model::{Marks, RichText};
use crate::rich_text::wrap::is_cjk;
use crate::theme;
use crate::theme::Theme;
use crate::variables::variable_ranges;
use gpui::*;
use std::ops::Range;

#[derive(Clone)]
pub(crate) struct TextSpec {
    pub(crate) size: f32,
    pub(crate) line_height: f32,
    pub(crate) weight: FontWeight,
    pub(crate) color: Hsla,
    pub(crate) mono: bool,
    pub(crate) strike_all: bool,
    pub(crate) wrap: bool,
    /// CSS letter-spacing in px (headings use -0.02em).
    pub(crate) letter_spacing: f32,
    /// Text colours and highlights at .7 opacity (inside a quote:
    /// `.docx-quote_container-block .textHighlight { opacity: .7 }`).
    pub(crate) dim_marks: bool,
    /// Links are underlined while the caret is in their block.
    pub(crate) link_underline: bool,
    /// Document text: drawn in the theme's body font (fields keep the UI font).
    pub(crate) doc_font: bool,
    /// A family of its own (headings, the title), else the body's.
    pub(crate) font: Option<&'static str>,
    /// Everything italic (a theme's quotes).
    pub(crate) italic: bool,
    /// Inline formulas kept inside the line box (captions: their field shows the source while
    /// typed in, so a row grown for a formula would jump on leaving it).
    pub(crate) caption_math: bool,
    /// Unwrapped lines too long for the box are cut short of its right edge with an ellipsis
    /// (a table column whose Wrap is off).
    pub(crate) ellipsis: bool,
    /// Draw `{{ names }}` as variables.
    pub(crate) variables: bool,
    /// Which `[[targets]]` are drawn as something to press.
    pub(crate) is_known_target: fn(&str) -> bool,
}

impl TextSpec {
    /// The page body: 15pt, 1.25 × the natural line height.
    pub(crate) fn body() -> Self {
        TextSpec {
            size: theme::BODY_SIZE,
            line_height: theme::BODY_LINE,
            weight: FontWeight::NORMAL,
            color: Theme::text(),
            mono: false,
            strike_all: false,
            wrap: true,
            letter_spacing: 0.,
            dim_marks: false,
            link_underline: false,
            doc_font: true,
            font: None,
            italic: false,
            caption_math: false,
            ellipsis: false,
            variables: false,
            is_known_target: |_| false,
        }
    }
}

/// Colours code.
pub(super) type Highlight = Box<dyn Fn(&str) -> Vec<crate::highlight::Span>>;

pub(super) fn font_for(spec: &TextSpec, m: &Marks) -> Font {
    let code = spec.mono || m.code;
    let family: SharedString = if code {
        theme::CODE_FONT.into()
    } else if let Some(f) = spec.font {
        f.into()
    } else if spec.doc_font {
        theme::BODY_FONT.into()
    } else {
        theme::UI_FONT.into()
    };
    Font {
        family,
        features: FontFeatures::default(),
        // a field drawn as the UI's own labels (`font` the UI's sans: a table's cell) falls back as they do
        fallbacks: if spec.font == Some(theme::UI_FONT) {
            None
        } else {
            Some(FontFallbacks::from_fonts(vec!["PingFang SC".into(), "Apple Color Emoji".into()]))
        },
        weight: if m.bold { bold_weight() } else { spec.weight },
        style: if m.italic || spec.italic { FontStyle::Italic } else { FontStyle::Normal },
    }
}

/// `strong { font-weight }` (700).
fn bold_weight() -> FontWeight {
    theme::BOLD
}

pub(super) fn span_color(spec: &TextSpec, m: &Marks) -> Hsla {
    if m.link.is_some() {
        return Theme::link();
    }
    match m.text_color.as_ref().and_then(|c| theme::text_color(&c.0)) {
        Some(c) if spec.dim_marks => c.opacity(0.7),
        Some(c) => c,
        None => spec.color,
    }
}

/// A run's highlight, dimmed in a quote like its ink.
fn mark_bg(spec: &TextSpec, m: &Marks) -> Option<Hsla> {
    m.bg_color.as_ref().and_then(|c| theme::bg_color(&c.0)).map(|c| if spec.dim_marks { c.opacity(0.7) } else { c })
}

/// A family the platform has: a missing one resolves to GPUI's last-resort
/// face in its regular style, so quotes in bold or italic text lost theirs.
const QUOTE_FONT: &str = "Helvetica Neue";

pub(super) fn is_quote(ch: char) -> bool {
    matches!(ch, '\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}')
}

/// the curly quotes that belong to Chinese text, by byte offset: those
/// right next to a Han character or Chinese punctuation, and the other one of
/// their pair (`用“Simbi”打开`: both). They take the Chinese face, the rest
/// stay Latin. A quote with no pair (an apostrophe) goes by its own neighbours.
pub(super) fn cjk_quotes(text: &str) -> Vec<usize> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let chinese =
        |j: Option<usize>| j.and_then(|j| chars.get(j)).is_some_and(|&(_, ch)| is_cjk(ch) || is_cjk_punct(ch));
    let mut on: Vec<bool> =
        (0..chars.len()).map(|i| is_quote(chars[i].1) && (chinese(i.checked_sub(1)) || chinese(Some(i + 1)))).collect();
    let (mut double, mut single) = (vec![], vec![]);
    for (i, &(_, ch)) in chars.iter().enumerate() {
        let open = match ch {
            '\u{201C}' => {
                double.push(i);
                continue;
            }
            '\u{2018}' => {
                single.push(i);
                continue;
            }
            '\u{201D}' => double.pop(),
            '\u{2019}' => single.pop(),
            _ => continue,
        };
        if let Some(o) = open {
            let both = on[o] || on[i];
            (on[o], on[i]) = (both, both);
        }
    }
    chars.iter().zip(on).filter(|(_, on)| *on).map(|(&(at, _), _)| at).collect()
}

pub(crate) fn build_runs(
    text: &RichText,
    spec: &TextSpec,
    marked: Option<&Range<usize>>,
    highlight: Option<&Vec<crate::highlight::Span>>,
) -> Vec<TextRun> {
    let mut runs = vec![];
    let ascii = text.text.is_ascii();
    let chinese_quotes = if !ascii && text.text.chars().any(is_quote) { cjk_quotes(&text.text) } else { vec![] };
    // `#tag` in the link colour, grey on a card (a click searches for it); in page text, not code or a field
    let tags: Vec<Range<usize>> =
        if spec.mono || !spec.doc_font { vec![] } else { text.tag_spans().into_iter().map(|(r, _)| r).collect() };
    let variables = variable_ranges_in(text, spec);
    // Both the text runs and their cuts advance in byte order. Keep the
    // first live token, including across cuts inside a string or comment.
    let mut tokens = highlight.map_or(&[][..], Vec::as_slice);
    let ordered = tokens.is_sorted_by_key(|(r, _, _)| r.start);
    for (range, m) in text.spans() {
        // Split by the marked (IME) range and syntax highlight boundaries.
        let mut cuts = vec![range.start, range.end];
        for t in tags.iter().chain(&variables) {
            cuts.push(t.start.clamp(range.start, range.end));
            cuts.push(t.end.clamp(range.start, range.end));
        }
        if let Some(mr) = marked {
            cuts.push(mr.start.clamp(range.start, range.end));
            cuts.push(mr.end.clamp(range.start, range.end));
        }
        if let Some(h) = highlight {
            for (r, _, _) in h {
                cuts.push(r.start.clamp(range.start, range.end));
                cuts.push(r.end.clamp(range.start, range.end));
            }
        }
        // Curly quotes render in a Latin-width face (QUOTE_FONT) rather
        // than the body face's full-width ones, but in Chinese text in the
        // Chinese one (`cjk_quotes`).
        if !ascii {
            for (i, ch) in text.text[range.clone()].char_indices() {
                if is_quote(ch) || is_cjk_punct(ch) {
                    cuts.push(range.start + i);
                    cuts.push(range.start + i + ch.len_utf8());
                }
            }
        }
        cuts.sort();
        cuts.dedup();
        for w in cuts.windows(2) {
            let (a, b) = (w[0], w[1]);
            if a >= b {
                continue;
            }
            let mut color = span_color(spec, m);
            if !m.code && m.link.is_none() && tags.iter().any(|t| t.start <= a && b <= t.end) {
                color = Theme::link();
            }
            let in_variable = variables.iter().any(|v| v.start <= a && b <= v.end);
            if in_variable {
                color = Theme::link();
            }
            let mut hl_italic = false;
            while tokens.first().is_some_and(|(r, _, _)| r.end <= a) {
                tokens = &tokens[1..];
            }
            if let Some((_, hc, it)) = tokens
                .iter()
                .take_while(|(r, _, _)| !ordered || r.start <= a)
                .find(|(r, _, _)| r.start <= a && b <= r.end)
            {
                color = *hc;
                hl_italic = *it;
            }
            let in_marked = marked.is_some_and(|mr| mr.start <= a && b <= mr.end && mr.start < mr.end);
            let underline = if in_marked || m.underline || (spec.link_underline && m.link.is_some()) {
                Some(UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false })
            } else {
                None
            };
            let mut font = font_for(spec, m);
            if !spec.mono && !m.code {
                if text.text[a..b].chars().all(is_quote) {
                    // Cut one by one, so `a` is the quote.
                    font.family =
                        if chinese_quotes.binary_search(&a).is_ok() { CJK_PUNCT_FONT } else { QUOTE_FONT }.into();
                } else if text.text[a..b].chars().all(is_cjk_punct) {
                    font.family = CJK_PUNCT_FONT.into();
                }
            }
            if hl_italic {
                font.style = FontStyle::Italic;
            }
            if m.code && !spec.mono {
                font.weight = if m.bold { bold_weight() } else { FontWeight::NORMAL };
            }
            if in_variable {
                font.family = theme::CODE_FONT.into();
            } else if is_known_target(spec, m) {
                font.weight = if m.bold { bold_weight() } else { FontWeight::MEDIUM };
            }
            let background_color = mark_bg(spec, m);
            runs.push(TextRun {
                len: b - a,
                font,
                color: match background_color {
                    Some(b) => crate::theme::on_mark(color, b),
                    None => color,
                },
                background_color,
                underline,
                // Painted by `RichTextElement::paint`, see `paint_strikes`.
                strikethrough: None,
            });
        }
    }
    runs
}

/// GPUI has no letter-spacing: shift the glyphs of an unwrapped line the way
/// CSS does (the spacing goes after every character), widen each equation's
/// stand-in glyph to the equation's advance, and redo the wrapping on the
/// adjusted positions. Justified lines then widen the gaps of every row but
/// the last one.
/// The inline code spans of `text`, neighbours merged (a span half bold is one chip).
pub(super) fn code_ranges(text: &RichText) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = vec![];
    for (r, m) in text.spans() {
        if !m.code || r.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(l) if l.end == r.start => l.end = r.end,
            _ => out.push(r),
        }
    }
    out
}

fn is_known_target(spec: &TextSpec, marks: &Marks) -> bool {
    marks.link.as_deref().and_then(note_target).is_some_and(spec.is_known_target)
}

fn variable_ranges_in(text: &RichText, spec: &TextSpec) -> Vec<Range<usize>> {
    if spec.variables { variable_ranges(&text.text) } else { vec![] }
}

/// What the app around gives a meaning: the variables, and the targets that lead somewhere.
pub(super) fn meaningful_ranges(text: &RichText, spec: &TextSpec) -> Vec<Range<usize>> {
    let mut ranges = variable_ranges_in(text, spec);
    ranges.extend(text.spans().filter(|(_, marks)| is_known_target(spec, marks)).map(|(range, _)| range));
    ranges
}

/// Room inline code takes on each side of its glyphs: the chip's padding and the gap past it.
const CODE_GAP: f32 = 2.;

pub(super) fn code_edge(spec: &TextSpec) -> f32 {
    if spec.mono { 0. } else { theme::CHIP_PAD + CODE_GAP }
}

#[cfg(test)]
mod tests {

    /// curly quotes are drawn in `QUOTE_FONT` whatever the run's weight
    /// and style, so it must be a family the platform has: a missing one
    /// resolves every weight and style to one regular fallback face.
    #[test]
    fn quote_font_keeps_bold_and_italic() {
        use gpui::{FontStyle, FontWeight};
        let ts = gpui::TextSystem::new(std::sync::Arc::new(gpui_platform_apple::AppleTextSystem::new()));
        let id = |family: &str, weight, style| {
            ts.resolve_font(&gpui::Font { weight, style, ..gpui::font(family.to_string()) })
        };
        for family in [crate::rich_text::runs::QUOTE_FONT, "No Such Family"] {
            let regular = id(family, FontWeight::NORMAL, FontStyle::Normal);
            let differ = regular != id(family, FontWeight::BOLD, FontStyle::Normal)
                && regular != id(family, FontWeight::NORMAL, FontStyle::Italic);
            assert_eq!(differ, family == crate::rich_text::runs::QUOTE_FONT, "{family}");
        }
    }
}
