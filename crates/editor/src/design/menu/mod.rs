//! Menus and popovers (shadcn's `DropdownMenu` / `Popover`): the floating surface, its rows, labels
//! and separators.
//!
//! ```ignore
//! Popover::new("row-menu").menu().min_w(px(180.))
//!     .child(MenuItem::new("rename").icon("pen-line").label("Rename").on_click(…))
//!     .child(MenuSeparator::new())
//!     .child(MenuItem::new("delete").icon("bin").label("Delete").destructive(true))
//! ```
//!
//! A menu's rows sit `PAD` in from every side; code that places a submenu beside a row adds up
//! `PAD`, `ROW_H` and `SEP_H` rather than measuring.
pub(super) mod grace;
pub(super) mod item;
mod keys;
pub(crate) mod place;
mod rows;

use crate::design::base::{element, under};
use crate::design::menu::grace::{SUB, submenu_area};
use crate::design::menu::item::MenuItem;
use crate::design::menu::keys::{FOCUS_SUB, Keys, focus_first_later, menu_key, open_keys};
use crate::design::menu::place::set_viewport;
use crate::design::menu::rows::{MenuScope, Shared};
use crate::design::{G, geo};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::rc::Rc;

/// What a row, or closing a menu, does.
pub(crate) type Act = Rc<dyn Fn(&mut Window, &mut App)>;

pub(crate) const PAD: f32 = G.menu_pad;

/// A row's height.
pub(crate) const ROW_H: f32 = G.menu_row_h;

/// A separator with its margin (my-1).
pub(crate) const SEP_H: f32 = SEP_W + 2. * SEP_MY;

const SEP_MY: f32 = 4.;

/// The rule's thickness: a 0.5pt hairline.
const SEP_W: f32 = 0.5;

/// A label row's height (py-1.5 over text-xs).
pub(crate) const LABEL_H: f32 = 28.;

/// A menu's least width (`min-w-32`).
pub(crate) const MIN_W: f32 = 128.;

/// The floating surface: `popover` on affectUI's edge (`crate::design::shadow::popover`), `rounded-md`, 14pt text.
/// It has an opaque ground, which the shadow-drawn edge needs. `menu()` makes it a column of rows
/// (`DropdownMenuContent`: p-1, at least 128 wide).
#[derive(IntoElement)]
pub(crate) struct Popover {
    id: ElementId,
    base: Stateful<Div>,
    menu: bool,
    padded: bool,
    fit: Option<f32>,
    handle: Option<ScrollHandle>,
    inset: Option<f32>,
    sub: bool,
    keys: Option<Act>,
    still: bool,
    modal: Option<Act>,
}

element!(Popover, parent);

impl Popover {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Popover {
            base: div().id(id.clone()),
            id,
            menu: false,
            padded: false,
            fit: None,
            handle: None,
            inset: None,
            sub: false,
            keys: None,
            still: false,
            modal: None,
        }
    }

    /// A column of menu rows, `PAD` above and below them (rows keep `PAD` from the sides), `min-w-32`.
    pub(crate) fn menu(mut self) -> Self {
        self.menu = true;
        self
    }

    /// A popover holding a form: padded 16 (p-4), a column with 16 between its fields (gap-4).
    pub(crate) fn padded(mut self) -> Self {
        self.padded = true;
        self
    }

    /// At most `max_h` tall (`room`), the rest scrolling under the shared scrollbar (`scroll::ScrollBar`).
    pub(crate) fn fit(mut self, max_h: f32) -> Self {
        self.fit = Some(max_h);
        self
    }

    /// The open submenu of a row (`DropdownMenuSubContent`): where it is is the far end of the
    /// pointer's grace area (`submenu_area`).
    pub(crate) fn submenu(mut self) -> Self {
        self.sub = true;
        self
    }

    /// Base UI's modal menu (`Menu.Root` `modal`, on by default; a `ContextMenu` too): while it is
    /// open the rest of the window doesn't answer the pointer. A press outside it only runs `close`
    /// (with the caller's own `on_mouse_down_out`, which still sees it): the row, button or page
    /// under the pointer neither lights up nor takes the press, the wheel doesn't scroll what is
    /// under it. A submenu is part of its menu's and never modal itself; nor is a popover that isn't
    /// a menu (Base UI's `Popover` `modal` is off by default).
    pub(crate) fn modal(mut self, close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.modal = Some(Rc::new(close));
        self
    }

    /// It doesn't come in (`motion::Enter`): a popover's face on something that isn't a layer
    /// opening (a floating toolbar following the selection).
    pub(crate) fn still(mut self) -> Self {
        self.still = true;
        self
    }
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (g, menu, padded) = (geo(), self.menu, self.padded);
        set_viewport(window);
        let fit = self.fit.map(|h| {
            let id = self.id.clone();
            let st = window.use_keyed_state((self.id.clone(), "fit"), cx, move |_, _| {
                (ScrollHandle::new(), Rc::new(crate::design::scroll::ScrollBar::rounded(g.menu_r).remembered(&id)))
            });
            let (own, bar) = st.read(cx).clone();
            (h, (self.handle.clone().unwrap_or(own), bar))
        });
        let inset = self.inset.unwrap_or(if padded { g.popover_pad } else { PAD });
        let (keys, rows) = match self.keys.clone() {
            Some(close) => {
                let k = window
                    .use_keyed_state((self.id.clone(), "keys"), cx, |_, cx| Keys {
                        handle: cx.focus_handle(),
                        rows: Shared::default(),
                        opened: false,
                        back: None,
                    })
                    .clone();
                let first = !k.read(cx).opened;
                if first {
                    k.update(cx, |k, _| k.opened = true);
                }
                let (handle, rows) = {
                    let k = k.read(cx);
                    (k.handle.clone(), k.rows.clone())
                };
                rows.borrow_mut().keys = true;
                if first {
                    open_keys(&k, self.sub, window, cx);
                }
                // → on its row asked for it: the submenu takes the focus, though it was open already
                if self.sub && FOCUS_SUB.with(|f| f.take()) {
                    focus_first_later(&rows, &handle, window);
                }
                (Some((handle, close, k)), Some(rows))
            }
            None => (None, None),
        };
        // the scrollbar's lane goes on the outside: a width the caller set grows by it, the content keeps its own
        let room = fit.as_ref().map_or(0., |(_, (_, bar))| bar.room(inset));
        let mut base = self.base;
        let own_right = crate::design::scroll::widen(base.style(), room);
        let d = under(base, |d| {
            d.occlude()
                .bg(crate::design::color::popover())
                .rounded(px(g.menu_r))
                .shadow(crate::design::shadow::popover())
                .font_family(crate::theme::UI_FONT)
                .text_size(px(g.text))
                .line_height(px(crate::design::text::SM_LINE))
                .text_color(crate::design::color::foreground())
                .when(menu, |d| d.min_w(px(MIN_W)).py(px(PAD)).flex().flex_col())
                .when(padded, |d| d.p(px(g.popover_pad)).flex().flex_col().gap(px(g.popover_gap)))
                .when(own_right, |d| d.pr(px(if padded { g.popover_pad } else { 0. } + room)))
                .when_some(fit, |d, (h, (handle, bar))| {
                    d.max_h(px(h)).overflow_y_scroll().track_scroll(&handle).child(bar.render(&handle))
                })
                .when(self.sub, |d| d.child(submenu_area()))
                // a menu (not a submenu) painted: the submenus painted after it are its own
                // (a point among the rows, as the scrollbar's: a child the box's size would be counted as its
                // content, its padding again on top, and every menu that fits would scroll by that)
                .when(menu && !self.sub, |d| {
                    d.child(
                        canvas(|_, _, _| SUB.with(|s| s.borrow_mut().clear()), |_, _, _, _| {})
                            .absolute()
                            .top(relative(0.5))
                            .left(relative(0.5))
                            .size_0(),
                    )
                })
        });
        let sub = self.sub;
        let d = match (keys, rows.clone()) {
            (Some((handle, close, k)), Some(rows)) => d
                .track_focus(&handle)
                .key_context("Menu")
                .on_key_down(move |ev, window, cx| menu_key(ev, &rows, &handle, sub, &close, &k, window, cx)),
            _ => d,
        };
        let modal = if self.sub || !menu { None } else { self.modal.clone().or(self.keys.clone()) };
        let scope = MenuScope { id: self.id.clone(), child: d.into_any_element(), rows, modal };
        // `data-open:animate-in`, from the side the pointer that opened it is on
        if self.still {
            scope.into_any_element()
        } else {
            crate::design::motion::Enter::new((self.id, "enter"), scope, crate::design::motion::MENU).into_any_element()
        }
    }
}

element!(MenuItem);
