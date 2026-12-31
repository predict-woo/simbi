//! A block's marks as the font runs and chips it is drawn with.

use std::{ops::Range, rc::Rc};

use fdl_core::model::{Inline, Marks, RichText};
use gpui_kit::*;

use crate::{
    equations::{Equation, EquationCache},
    links::LinkTarget,
};

/// What takes an object's place in the shaped text. It has the same length in
/// UTF-8 as the object character, so offsets stay the same.
const STAND_IN: &str = "\u{2013}";
const OBJECT: &str = "\u{fffc}";

/// How one block's text is set.
#[derive(Clone)]
pub(crate) struct TextStyle {
    pub font: Font,
    pub mono: Font,
    pub size: Pixels,
    pub line_height: Pixels,
    pub color: Hsla,
    pub link: Hsla,
    pub chip: Hsla,
    pub accent_chip: Hsla,
    pub mistake: Hsla,
    pub strike: bool,
}

/// A rounded background behind a few characters, such as inline code.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Chip {
    pub range: Range<usize>,
    pub color: Hsla,
}

/// A character that something else is drawn in place of.
#[derive(Clone)]
pub(crate) struct Object {
    pub at: usize,
    pub drawing: Drawing,
}

#[derive(Clone)]
pub(crate) enum Drawing {
    Label(SharedString),
    /// A footnote's number.
    Raised(SharedString),
    Equation(Rc<Equation>),
    /// The source of an equation that has a mistake in it.
    BrokenEquation(SharedString),
}

/// Text ready to shape.
#[derive(Clone, Default)]
pub(crate) struct StyledText {
    pub text: SharedString,
    pub runs: Vec<TextRun>,
    pub chips: Vec<Chip>,
    pub objects: Vec<Object>,
}

impl StyledText {
    /// Text in one color, as a placeholder is.
    pub fn plain(text: SharedString, color: Hsla, style: &TextStyle) -> Self {
        let run = TextRun { color, ..text_run(text.len(), style.font.clone(), style) };
        Self { runs: if text.is_empty() { vec![] } else { vec![run] }, text, ..Self::default() }
    }

    /// Code, colored by `highlights`: ordered ranges that do not overlap.
    pub fn code(text: SharedString, highlights: &[(Range<usize>, HighlightStyle)], style: &TextStyle) -> Self {
        let mut runs = Vec::with_capacity(highlights.len() * 2 + 1);
        let mut at = 0;
        let mut push = |len: usize, highlight: Option<&HighlightStyle>| {
            if len == 0 {
                return;
            }
            let mut run = text_run(len, style.mono.clone(), style);
            if let Some(highlight) = highlight {
                run.color = highlight.color.unwrap_or(run.color);
                run.font.weight = highlight.font_weight.unwrap_or(run.font.weight);
                run.font.style = highlight.font_style.unwrap_or(run.font.style);
            }
            runs.push(run);
        };
        for (range, highlight) in highlights {
            push(range.start - at, None);
            push(range.len(), Some(highlight));
            at = range.end;
        }
        push(text.len() - at, None);
        Self { text, runs, ..Self::default() }
    }

    /// Text with its marks. `variables` are the ranges of `{{ names }}`, and
    /// `known` says which `[[targets]]` lead somewhere. The equations in it are
    /// set for `display` if they are a block of their own.
    pub fn marked(
        rich: &RichText,
        display: bool,
        variables: &[Range<usize>],
        known: fn(&str) -> bool,
        equations: &EquationCache,
        style: &TextStyle,
    ) -> Self {
        let mut styled = Self::default();
        for (range, marks) in rich.spans() {
            styled.push_span(range, marks, known, style);
        }
        for range in variables {
            styled.set_variable(range.clone(), style);
        }
        styled.add_objects(rich, display, equations);
        styled.text = rich.text.replace(OBJECT, STAND_IN).into();
        styled
    }

    fn push_span(&mut self, range: Range<usize>, marks: &Marks, known: fn(&str) -> bool, style: &TextStyle) {
        let mut run = text_run(range.len(), if marks.code { style.mono.clone() } else { style.font.clone() }, style);
        if marks.bold {
            run.font.weight = FontWeight::BOLD;
        }
        if marks.italic {
            run.font.style = FontStyle::Italic;
        }
        if marks.strike {
            run.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None });
        }
        if marks.underline {
            run.underline = Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false });
        }
        if marks.code {
            self.chips.push(Chip { range: range.clone(), color: style.chip });
        }
        match marks.link.as_deref().map(LinkTarget::parse) {
            Some(LinkTarget::Note(target)) if known(target) => {
                run.color = style.link;
                run.font.weight = FontWeight::MEDIUM;
                self.chips.push(Chip { range, color: style.accent_chip });
            }
            Some(LinkTarget::Note(_)) => run.color = style.color.opacity(0.6),
            Some(LinkTarget::Url(_)) => {
                run.color = style.link;
                run.underline =
                    Some(UnderlineStyle { thickness: px(1.), color: Some(style.link.opacity(0.35)), wavy: false });
            }
            None => {}
        }
        if marks.inline.is_some() {
            run.color = transparent_black();
        }
        self.runs.push(run);
    }

    /// Underlines misspelled words the way the Mac does.
    pub fn with_mistakes(mut self, words: &[Range<usize>], style: &TextStyle) -> Self {
        let mark = UnderlineStyle { thickness: px(1.), color: Some(style.mistake), wavy: true };
        for word in words {
            self.restyle(word, |run| run.underline = Some(mark));
        }
        self
    }

    fn set_variable(&mut self, range: Range<usize>, style: &TextStyle) {
        self.restyle(&range, |run| {
            run.font = style.mono.clone();
            run.color = style.link;
        });
        self.chips.push(Chip { range, color: style.accent_chip });
    }

    /// Changes how `range` is set, splitting the runs it crosses.
    fn restyle(&mut self, range: &Range<usize>, change: impl Fn(&mut TextRun)) {
        let mut at = 0;
        let mut runs = Vec::with_capacity(self.runs.len() + 2);
        for run in self.runs.drain(..) {
            let here = at..at + run.len;
            at = here.end;
            let start = range.start.clamp(here.start, here.end);
            let end = range.end.clamp(start, here.end);
            for (len, inside) in [(start - here.start, false), (end - start, true), (here.end - end, false)] {
                if len == 0 {
                    continue;
                }
                let mut part = TextRun { len, ..run.clone() };
                if inside {
                    change(&mut part);
                }
                runs.push(part);
            }
        }
        self.runs = runs;
    }

    fn add_objects(&mut self, rich: &RichText, display: bool, equations: &EquationCache) {
        for (range, marks) in rich.spans() {
            let Some(inline) = &marks.inline else { continue };
            for (at, _) in rich.text[range.clone()].match_indices(OBJECT) {
                self.objects.push(Object { at: range.start + at, drawing: drawing(inline, display, equations) });
            }
        }
    }
}

fn drawing(inline: &Inline, display: bool, equations: &EquationCache) -> Drawing {
    if let Some(source) = inline.equation() {
        match equations.get(source, display) {
            Some(equation) => Drawing::Equation(equation),
            None if source.trim().is_empty() => Drawing::BrokenEquation("Empty equation".into()),
            None => Drawing::BrokenEquation(source.trim().replace('\n', " ").into()),
        }
    } else if let Some(id) = inline.footnote() {
        Drawing::Raised(id.to_owned().into())
    } else if let Some(link) = inline.doc_link() {
        Drawing::Label(link.title.clone().into())
    } else {
        Drawing::Label("…".into())
    }
}

fn text_run(len: usize, font: Font, style: &TextStyle) -> TextRun {
    TextRun {
        len,
        font,
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: style.strike.then_some(StrikethroughStyle { thickness: px(1.), color: None }),
    }
}
