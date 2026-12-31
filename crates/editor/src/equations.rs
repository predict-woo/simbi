//! Equations, set by RaTeX in KaTeX's fonts.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui_kit::*;
use ratex_layout::{LayoutOptions, layout, to_display_list, validate_layout};
use ratex_svg::{SvgOptions, render_to_svg};
use ratex_types::math_style::MathStyle;

/// The formulas' fonts look small beside running text. KaTeX's own factor.
const SCALE: f32 = 1.21;
/// Room for strokes that reach past the box of a drawing, in em.
const MARGIN: f32 = 0.1;
/// The size drawings are made in. They are scaled from there.
const DRAWN_SIZE: f32 = 100.;

/// A set equation. Its lengths are in em.
pub(crate) struct Equation {
    key: SharedString,
    svg: String,
    width: f32,
    ascent: f32,
    depth: f32,
}

impl Equation {
    /// Sets `source`, larger if it is for `display` on a line of its own. `None`
    /// if it is not valid LaTeX, or nothing would show.
    pub fn set(source: &str, display: bool) -> Option<Self> {
        let style = if display { MathStyle::Display } else { MathStyle::Text };
        let formula = ratex_parser::parser::parse(source.trim()).ok()?;
        let layout = layout(&formula, &LayoutOptions::default().with_style(style));
        validate_layout(&layout).ok()?;
        let list = to_display_list(&layout);
        if list.items.is_empty() {
            return None;
        }
        let options = SvgOptions {
            font_size: DRAWN_SIZE.into(),
            padding: (DRAWN_SIZE * MARGIN).into(),
            embed_glyphs: true,
            ..SvgOptions::default()
        };
        Some(Self {
            // gpui keeps the drawings by name, for as long as the app runs.
            key: format!("equation:{display}:{source}").into(),
            svg: render_to_svg(&list, &options),
            width: list.width as f32,
            ascent: list.height as f32,
            depth: list.depth as f32,
        })
    }

    /// How wide it is, and how far it reaches above and below the baseline, in
    /// text of `size`.
    pub fn extent(&self, size: Pixels) -> (Pixels, Pixels, Pixels) {
        let em = size * SCALE;
        (em * self.width, em * self.ascent, em * self.depth)
    }

    pub fn paint(&self, baseline: Point<Pixels>, text_size: Pixels, color: Hsla, window: &mut Window, cx: &App) {
        let (width, ascent, depth) = self.extent(text_size);
        let margin = text_size * SCALE * MARGIN;
        let origin = baseline - point(margin, ascent + margin);
        let bounds = Bounds::new(origin, size(width + margin * 2., ascent + depth + margin * 2.));
        let unmoved = TransformationMatrix::default();
        if let Err(error) = window.paint_svg(bounds, self.key.clone(), Some(self.svg.as_bytes()), unmoved, color, cx) {
            tracing::warn!(%error, "could not paint an equation");
        }
    }
}

/// A source, and whether it is on display.
type Key = (String, bool);

/// The equations set so far, `None` for those with a mistake.
#[derive(Default)]
pub(crate) struct EquationCache(RefCell<HashMap<Key, Option<Rc<Equation>>>>);

impl EquationCache {
    pub fn get(&self, source: &str, display: bool) -> Option<Rc<Equation>> {
        let mut cache = self.0.borrow_mut();
        cache.entry((source.to_owned(), display)).or_insert_with(|| Equation::set(source, display).map(Rc::new)).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::Equation;

    #[test]
    fn an_equation_is_drawn_without_fonts_of_its_own() {
        let equation = Equation::set("E = mc^2", false).expect("valid LaTeX");
        assert!(equation.svg.contains("<path") && !equation.svg.contains("<text"));
        assert!(equation.width > 3. && equation.ascent > 0.5);
    }

    #[test]
    fn a_fraction_on_its_own_line_is_taller_than_in_a_sentence() {
        let height = |display| {
            let equation = Equation::set("\\frac{a}{b}", display).expect("valid LaTeX");
            equation.ascent + equation.depth
        };
        assert!(height(true) > height(false));
    }

    #[test]
    fn what_is_not_latex_is_not_drawn() {
        for source in ["\\frac{a", "\\nosuchcommand", "", "  "] {
            assert!(Equation::set(source, false).is_none(), "{source:?}");
        }
    }
}
