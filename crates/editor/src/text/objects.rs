//! What is drawn in place of object characters: labels and equations.

use std::rc::Rc;

use gpui_kit::*;

use super::runs::{Drawing, Object, TextStyle};
use crate::equations::Equation;

pub(super) struct PlacedObject {
    /// The object character's offset in the block's text.
    pub at: usize,
    pub width: Pixels,
    /// How far it reaches from the baseline, if it may need a taller row.
    pub ascent: Pixels,
    pub descent: Pixels,
    ink: Ink,
}

enum Ink {
    Text { line: Box<ShapedLine>, raise: Pixels },
    Equation { equation: Rc<Equation>, size: Pixels, color: Hsla },
}

impl PlacedObject {
    pub fn new(object: &Object, style: &TextStyle, window: &Window) -> Self {
        let text = |label: &SharedString, font: &Font, size: Pixels, color: Hsla, raise: Pixels| {
            let run = TextRun {
                len: label.len(),
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(label.clone(), size, &[run], None);
            let (width, line) = (line.width(), Box::new(line));
            Self { at: object.at, width, ascent: px(0.), descent: px(0.), ink: Ink::Text { line, raise } }
        };
        match &object.drawing {
            Drawing::Label(label) => text(label, &style.font, style.size, style.color, px(0.)),
            Drawing::Raised(label) => text(label, &style.font, style.size * 0.7, style.link, style.size * 0.35),
            Drawing::BrokenEquation(source) => text(source, &style.mono, style.size * 0.9, style.mistake, px(0.)),
            Drawing::Equation(equation) => {
                let (width, ascent, descent) = equation.extent(style.size);
                let ink = Ink::Equation { equation: equation.clone(), size: style.size, color: style.color };
                Self { at: object.at, width, ascent, descent, ink }
            }
        }
    }

    /// Draws it in a line whose box starts at `origin`.
    pub fn paint(
        &self,
        origin: Point<Pixels>,
        baseline: Pixels,
        line_height: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        match &self.ink {
            Ink::Text { line, raise } => {
                let origin = origin - point(px(0.), *raise);
                if let Err(error) = line.paint(origin, line_height, TextAlign::Left, None, window, cx) {
                    tracing::warn!(%error, "could not paint a label");
                }
            }
            Ink::Equation { equation, size, color } => {
                equation.paint(origin + point(px(0.), baseline), *size, *color, window, cx);
            }
        }
    }
}
