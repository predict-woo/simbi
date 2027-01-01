//! A rule between things.

use super::color;
use gpui::prelude::FluentBuilder;
use gpui::*;

/// A rule in a page or a card (`Separator`: 1pt `border`), across by default; `vertical()` stands
/// it up (in a toolbar).
#[derive(IntoElement)]
pub(crate) struct Separator {
    base: Div,
    vertical: bool,
}
impl Styled for Separator {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}
impl Default for Separator {
    fn default() -> Self {
        Self::new()
    }
}
impl Separator {
    pub(crate) fn new() -> Self {
        Separator { base: div(), vertical: false }
    }
    pub(crate) fn vertical(mut self) -> Self {
        self.vertical = true;
        self
    }
}
impl RenderOnce for Separator {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        let mut d = d
            .flex_none()
            .bg(color::border())
            .when(self.vertical, |d| d.w(px(1.)).h_full())
            .when(!self.vertical, |d| d.h(px(1.)).w_full());
        d.style().refine(&caller);
        d
    }
}
