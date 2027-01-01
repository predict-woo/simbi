//! What every component shares: it wraps one `Stateful<Div>` that the caller styles and wires up
//! (`.w()`, `.on_click()`, `.tip()` …) before it renders, and on render lays the component's own
//! look *under* the caller's, so the caller's sizes and colours win. The pointer's look (`hover`) is
//! the component's: ask for a state (`selected`, `disabled`) instead of restyling it.

use gpui::*;

/// `d` with `own` applied first and the caller's refinements (already on `d`) over it.
pub(crate) fn under(mut d: Stateful<Div>, own: impl FnOnce(Stateful<Div>) -> Stateful<Div>) -> Stateful<Div> {
    let caller = std::mem::take(d.style());
    let mut d = own(d);
    d.style().refine(&caller);
    d
}

/// Text in the UI face that keeps full-width punctuation at full width.
pub(crate) fn label(s: SharedString) -> crate::design::ui_text::UiText {
    crate::design::ui_text::ui_text(s)
}

/// The traits that let a component take the caller's styling, handlers and tooltips.
macro_rules! element {
    ($t:ty) => {
        impl gpui::Styled for $t {
            fn style(&mut self) -> &mut gpui::StyleRefinement {
                gpui::Styled::style(&mut self.base)
            }
        }
        impl gpui::InteractiveElement for $t {
            fn interactivity(&mut self) -> &mut gpui::Interactivity {
                self.base.interactivity()
            }
        }
        impl gpui::StatefulInteractiveElement for $t {}
        impl crate::design::tooltip::TipExt for $t {
            fn tip_label(mut self, label: String, side: crate::design::tooltip::TipSide) -> Self {
                self.base = self.base.tip_label(label, side);
                self
            }
        }
    };
    ($t:ty, parent) => {
        element!($t);
        impl gpui::ParentElement for $t {
            fn extend(&mut self, elements: impl IntoIterator<Item = gpui::AnyElement>) {
                self.base.extend(elements)
            }
        }
    };
}
pub(crate) use element;

/// One of the editor's icons, by its file's name under `assets/quiet/icons`.
pub(crate) fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg().path(SharedString::from(format!("quiet/icons/{name}.svg"))).size(px(size)).flex_none().text_color(color)
}

thread_local! {
    /// Raised surfaces (a popover, a dialog, a card) being laid out around the current element.
    static RAISED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Whether the component being drawn sits on a raised surface: in the dark look that surface is
/// `muted` itself (#262626), so what shadcn fills with `muted` there steps up (`color::accent`).
pub(crate) fn raised() -> bool {
    RAISED.with(|r| r.get()) > 0
}

pub(crate) fn in_raised<R>(f: impl FnOnce() -> R) -> R {
    RAISED.with(|r| r.set(r.get() + 1));
    let out = f();
    RAISED.with(|r| r.set(r.get() - 1));
    out
}
