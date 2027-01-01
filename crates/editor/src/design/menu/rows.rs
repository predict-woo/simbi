//! What a menu knows of its rows: which are there, and which one is lit.
//!
//! Radix's rule: a menu highlights at most one row, the pointer's or the keyboard's, whichever moved
//! last; when the pointer leaves the rows, none (the keyboard's row comes back only when the keyboard
//! moves). A row whose submenu is open (`MenuItem::open`, shadcn's `data-open:bg-accent`) is lit
//! whatever the pointer does; Radix closes the submenu when the pointer reaches a sibling, and the
//! callers do too. A popover is one menu (`MenuScope`): its rows (those not inside a nearer popover)
//! check in while it prepaints, it picks the lit one before it paints, and each row paints its fill
//! only if it is that one. A lit row's text is `accent-foreground`: the rows read the last pick while
//! they lay out, and a changed pick draws one more frame. A submenu is a popover of its own. A row
//! outside any popover (a list in a dialog) keeps the plain `hover` fill.

use crate::design::menu::Act;
use crate::design::menu::grace::{MENUS, holding, watch_grace};
use gpui::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A menu's rows this frame and what was lit, kept across frames under the popover's id.
#[derive(Default)]
pub(super) struct Rows {
    /// Each row, in order.
    pub(super) now: Vec<Row>,
    /// A keyboard menu (`Popover::keyboard`): its rows take the focus.
    pub(super) keys: bool,
    pub(super) lit: Option<ElementId>,
    /// The pointer has the say (else the keyboard: the `selected` row).
    pub(super) pointer: bool,
    /// The pick has changed since the rows laid out (their text colour is a frame behind).
    stale: bool,
    /// The pointer moved over a row while the keyboard had the say.
    moved: bool,
    last_hover: Option<ElementId>,
    last_sel: Option<ElementId>,
}

pub(super) type Shared = Rc<RefCell<Rows>>;

/// One row as it checked in: its hitbox, whether it is `selected` (or focused), and for a keyboard
/// menu its focus, what → does on it and its label (for a letter typed).
pub(super) struct Row {
    pub(super) id: ElementId,
    pub(super) hit: Hitbox,
    selected: bool,
    pub(super) off: bool,
    pub(super) focus: Option<FocusHandle>,
    pub(super) opens: Option<Act>,
    pub(super) label: Option<SharedString>,
}

thread_local! {
    /// Popovers being laid out around the current element (rows inside one leave `hover` to it).
    pub(super) static DEPTH: Cell<u32> = const { Cell::new(0) };
    /// The menu whose rows are prepainting or painting.
    static SCOPE: RefCell<Option<Shared>> = const { RefCell::new(None) };
    /// The menu whose rows are laying out.
    pub(super) static LAYOUT: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

fn in_scope<R>(rows: Shared, f: impl FnOnce() -> R) -> R {
    let prev = SCOPE.with(|s| s.replace(Some(rows)));
    let r = f();
    SCOPE.with(|s| *s.borrow_mut() = prev);
    r
}

pub(super) fn scope() -> Option<Shared> {
    SCOPE.with(|s| s.borrow().clone())
}

pub(super) struct MenuScope {
    pub(super) id: ElementId,
    pub(super) child: AnyElement,
    pub(super) rows: Option<Shared>,
    pub(super) modal: Option<Act>,
}

impl MenuScope {
    /// The rows: a keyboard menu's own (its key handler reads them too), else kept under its id.
    fn rows(&self, id: Option<&GlobalElementId>, window: &mut Window) -> Shared {
        if let Some(r) = &self.rows {
            return r.clone();
        }
        window.with_element_state(id.unwrap(), |s: Option<Shared>, _| {
            let s = s.unwrap_or_default();
            (s.clone(), s)
        })
    }
}

impl Element for MenuScope {
    type RequestLayoutState = ();
    type PrepaintState = (bool, Option<Hitbox>);
    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let rows = self.rows(id, window);
        rows.borrow_mut().stale = false;
        DEPTH.with(|d| d.set(d.get() + 1));
        let prev = LAYOUT.with(|s| s.replace(Some(rows)));
        let l = crate::design::base::in_raised(|| self.child.request_layout(window, cx));
        LAYOUT.with(|s| *s.borrow_mut() = prev);
        DEPTH.with(|d| d.set(d.get() - 1));
        (l, ())
    }
    /// Whether a scrollbar inside found its room a frame behind (`scroll::unsettled`): this frame
    /// isn't painted. A modal menu first lays a sheet over the whole window, under itself and
    /// whatever it hangs off later (its submenus): what is under the sheet isn't hovered.
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> (bool, Option<Hitbox>) {
        let sheet = self.modal.as_ref().map(|_| {
            window.insert_hitbox(Bounds::new(Point::default(), window.viewport_size()), HitboxBehavior::BlockMouse)
        });
        let rows = self.rows(id, window);
        rows.borrow_mut().now.clear();
        MENUS.with(|m| {
            let mut m = m.borrow_mut();
            if !m.iter().any(|w| w.as_ptr() == Rc::as_ptr(&rows)) {
                m.push(Rc::downgrade(&rows));
            }
        });
        (
            crate::design::scroll::unsettled(|| {
                in_scope(rows, || self.child.prepaint(window, cx));
            }),
            sheet,
        )
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        (unsettled, sheet): &mut (bool, Option<Hitbox>),
        window: &mut Window,
        cx: &mut App,
    ) {
        if *unsettled {
            return;
        }
        // a press on the sheet (outside the menu and its submenus) closes it and goes no further
        if let (Some(sheet), Some(close)) = (sheet.clone(), self.modal.clone()) {
            window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !sheet.is_hovered(window) {
                    return;
                }
                cx.stop_propagation();
                close(window, cx);
            });
        }
        let rows = self.rows(id, window);
        {
            let r = &mut *rows.borrow_mut();
            // on the way to an open submenu the rows it crosses don't light (Radix's pointer grace)
            let hover =
                if holding() { None } else { r.now.iter().find(|x| x.hit.is_hovered(window)).map(|x| x.id.clone()) };
            let sel = r.now.iter().find(|x| x.selected).map(|x| x.id.clone());
            // the pointer took a row, left them all, or moved on one: it has the say
            if hover != r.last_hover || r.moved {
                r.pointer = true;
            }
            // the keyboard moved the selection: it has
            if sel != r.last_sel && sel.is_some() {
                r.pointer = false;
            }
            let lit = if r.pointer { hover.clone() } else { sel.clone() };
            // the rows' text took the old pick: once more
            if lit != r.lit && !r.stale {
                r.stale = true;
                window.request_animation_frame();
            }
            r.lit = lit;
            (r.last_hover, r.last_sel, r.moved) = (hover, sel, false);
        }
        in_scope(rows, || self.child.paint(window, cx));
    }
}

/// A row as its fill sees it.
pub(super) struct Light {
    pub(super) id: ElementId,
    pub(super) selected: bool,
    /// Its submenu is open.
    pub(super) open: bool,
    /// It has a submenu.
    pub(super) sub: bool,
    /// Disabled: the pointer on it lights none.
    pub(super) off: bool,
    pub(super) fill: Hsla,
    pub(super) radius: f32,
    /// What a keyboard menu's row adds: its focus, what it opens and the label typing finds it by.
    pub(super) keys: (Option<FocusHandle>, Option<Act>, Option<SharedString>),
}

/// A row's fill under a menu's rule: checks in while prepainting, paints `fill` if lit, and redraws
/// when the pointer comes or goes (or moves on it while the keyboard has the say).
pub(super) fn lit_fill(light: Light) -> impl IntoElement {
    let Light { id, selected, open, sub, off, fill, radius: r, keys } = light;
    canvas(
        move |bounds, window, _| {
            let rows = scope()?;
            let hit = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            let (focus, opens, label) = keys;
            rows.borrow_mut().now.push(Row { id: id.clone(), hit: hit.clone(), selected, off, focus, opens, label });
            Some((rows, hit, id))
        },
        move |bounds, state, window, _| {
            let Some((rows, hit, id)) = state else { return };
            if !off && (open || rows.borrow().lit.as_ref() == Some(&id)) {
                window.paint_quad(gpui::fill(bounds, fill).corner_radii(px(r)));
            }
            if open && sub {
                watch_grace(bounds, window);
            }
            let was = hit.is_hovered(window);
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, _| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let now = hit.is_hovered(window);
                if now != was {
                    window.refresh();
                } else if now && !rows.borrow().pointer {
                    rows.borrow_mut().moved = true;
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .inset_0()
}
