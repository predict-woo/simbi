//! The colors of the app around the editor, which its pages and menus are drawn in.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};

use gpui::Hsla;

/// What the app around gives the editor to draw with, in the light or the dark look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub is_dark: bool,
    /// What the text is written on.
    pub paper: Hsla,
    /// Menus and everything else above the paper.
    pub raised: Hsla,
    pub ink: Hsla,
    /// Captions, icons, bullets and hints.
    pub quiet_ink: Hsla,
    /// Borders and dividers.
    pub line: Hsla,
    /// Behind code, table headers and quiet buttons.
    pub tint: Hsla,
    /// A `tint` that is under the pointer, or the track of a switch that is off.
    pub strong_tint: Hsla,
    /// Links, the caret, and what is chosen or turned on.
    pub accent: Hsla,
    pub accent_hover: Hsla,
    /// Text and icons on `accent`.
    pub on_accent: Hsla,
    /// Behind selected text, which shows through it.
    pub selection: Hsla,
    /// What is broken, and what a click would delete.
    pub danger: Hsla,
    /// What could be better, such as grammar.
    pub advice: Hsla,
}

impl Look {
    /// Black on white, until the app around says otherwise.
    const PLAIN: Self = Self {
        is_dark: false,
        paper: gray(1.),
        raised: gray(1.),
        ink: gray(0.1),
        quiet_ink: gray(0.4),
        line: gray(0.88),
        tint: gray(0.94),
        strong_tint: gray(0.88),
        accent: gray(0.25),
        accent_hover: gray(0.15),
        on_accent: gray(1.),
        selection: Hsla { a: 0.2, ..gray(0.25) },
        danger: Hsla { h: 0., s: 0.7, l: 0.5, a: 1. },
        advice: Hsla { h: 0.35, s: 0.6, l: 0.35, a: 1. },
    };
}

const fn gray(lightness: f32) -> Hsla {
    Hsla { h: 0., s: 0., l: lightness, a: 1. }
}

static LOOK: RwLock<Look> = RwLock::new(Look::PLAIN);
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn set_look(look: Look) {
    let old = std::mem::replace(&mut *LOOK.write().unwrap_or_else(PoisonError::into_inner), look);
    if old != look {
        GENERATION.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn look() -> Look {
    #[cfg(test)]
    if let Some(look) = tests::LOOK.get() {
        return look;
    }
    *LOOK.read().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn dark() -> bool {
    look().is_dark
}

/// Changes with the look, so that what was drawn in the old one is drawn again.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

#[cfg(test)]
pub(crate) use tests::with_dark;

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui::Hsla;

    use super::{Look, gray};
    use crate::design::color;
    use crate::theme::Theme;

    type Role = (&'static str, fn() -> Hsla);

    thread_local! {
        /// The look a `with_look` block draws in, whatever the other tests do.
        pub(super) static LOOK: Cell<Option<Look>> = const { Cell::new(None) };
    }

    const DARK: Look = Look {
        is_dark: true,
        paper: gray(0.11),
        raised: gray(0.15),
        ink: gray(0.9),
        quiet_ink: gray(0.65),
        line: gray(0.2),
        tint: gray(0.16),
        strong_tint: gray(0.22),
        accent: gray(0.8),
        accent_hover: gray(0.85),
        on_accent: gray(0.1),
        ..Look::PLAIN
    };

    fn with_look<R>(look: Look, draw: impl FnOnce() -> R) -> R {
        let before = LOOK.replace(Some(look));
        let drawn = draw();
        LOOK.set(before);
        drawn
    }

    /// Draws in the light or the dark look, for tests that compare the two.
    pub(crate) fn with_dark<R>(on: bool, draw: impl FnOnce() -> R) -> R {
        with_look(if on { DARK } else { Look::PLAIN }, draw)
    }

    #[test]
    fn a_page_has_no_colors_but_those_of_the_look() {
        let roles: [Role; 33] = [
            ("text", Theme::text),
            ("quiet", Theme::quiet),
            ("placeholder", Theme::placeholder),
            ("link", Theme::link),
            ("link_hover", Theme::link_hover),
            ("primary", Theme::primary),
            ("bg_body", Theme::bg_body),
            ("raised", Theme::raised),
            ("tint", Theme::tint),
            ("card", Theme::card),
            ("line", Theme::line),
            ("fill_hover", Theme::fill_hover),
            ("fill_hover_strong", Theme::fill_hover_strong),
            ("fill_pressed", Theme::fill_pressed),
            ("caret", Theme::caret),
            ("selection", Theme::selection),
            ("block_hover", Theme::block_hover),
            ("block_selected", Theme::block_selected),
            ("block_ring", Theme::block_ring),
            ("drop_slot", Theme::drop_slot),
            ("size_cell_picked", Theme::size_cell_picked),
            ("table_bar_hover", Theme::table_bar_hover),
            ("table_bar_selected", Theme::table_bar_selected),
            ("control foreground", color::foreground),
            ("control popover", color::popover),
            ("control primary", color::primary),
            ("control secondary", color::secondary),
            ("control muted_foreground", color::muted_foreground),
            ("control accent", color::accent),
            ("control border", color::border),
            ("control ring", color::ring),
            ("control field", color::field),
            ("control switch_off", color::switch_off),
        ];
        for look in [Look::PLAIN, DARK] {
            with_look(look, || {
                for (name, role) in roles {
                    assert!(role().s < 0.01, "{name} is {:?} in a gray look", role());
                }
            });
        }
    }

    #[test]
    fn what_is_turned_on_has_the_accent() {
        let accent = Hsla { h: 0.2, s: 0.8, l: 0.3, a: 1. };
        with_look(Look { accent, ..Look::PLAIN }, || {
            for role in [Theme::link, Theme::primary, Theme::caret, color::primary, color::ring] {
                assert_eq!(role(), accent);
            }
        });
    }
}
