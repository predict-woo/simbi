//! Keyboard focus: a control shows its ring only while the keyboard is in use, a click doesn't take
//! the caret out of the note, and a menu that took the focus hands it back when it closes.

use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::RefCell;

thread_local! {
    /// The menus that took the focus, each with whom it took it from, latest last.
    static RETURN: RefCell<Vec<(WeakFocusHandle, WeakFocusHandle)>> = const { RefCell::new(Vec::new()) };
    /// The control whose ring shows, where it was last drawn (`ringed`).
    static RINGED: RefCell<Option<(Bounds<Pixels>, WeakFocusHandle)>> = const { RefCell::new(None) };
}

/// Where the control with the keys and its ring showing was last drawn: its tooltip shows as the
/// pointer's would.
pub(crate) fn ringed(window: &Window) -> Option<Bounds<Pixels>> {
    if !window.last_input_was_keyboard() {
        return None;
    }
    RINGED.with(|r| {
        r.borrow().as_ref().filter(|(_, h)| h.upgrade().is_some_and(|h| h.is_focused(window))).map(|(b, _)| *b)
    })
}

/// Notes where a ringed control is (`ringed`): a child the size of the control.
fn ring_mark(h: &FocusHandle) -> impl IntoElement {
    let h = h.downgrade();
    canvas(move |b, _, _| RINGED.with(|r| *r.borrow_mut() = Some((b, h))), |_, _, _, _| {}).absolute().inset_0()
}

/// `h` has the keys, and the keyboard is what put them there.
pub(crate) fn shows(h: &FocusHandle, window: &Window) -> bool {
    window.last_input_was_keyboard() && h.is_focused(window)
}

/// The focus ring: a 3pt band just outside a box with corners `r`, drawn as a hollow overlay so a
/// control without a fill shows a ring, not a blot. Its parent must be positioned.
pub(crate) fn ring(r: f32) -> Div {
    halo(r, false, super::color::focus_ring(), RING_W)
}

/// A `w` wide band of `c` round a box with corners `r`, from its outer edge. GPUI places an absolute
/// child from the padding box, so round a `bordered` box it starts one further out.
pub(crate) fn halo(r: f32, bordered: bool, c: Hsla, w: f32) -> Div {
    let o = w + if bordered { 1. } else { 0. };
    div()
        .absolute()
        .top(px(-o))
        .left(px(-o))
        .right(px(-o))
        .bottom(px(-o))
        .rounded(px(r + w))
        .border(px(w))
        .border_color(c)
}

pub(crate) const RING_W: f32 = 3.;

/// A focused control's colours: the ring, and a bordered control's edge.
#[derive(Clone, Copy)]
pub(crate) struct Tint {
    pub ring: Hsla,
    pub edge: Hsla,
}
impl Default for Tint {
    fn default() -> Self {
        Tint { ring: super::color::focus_ring(), edge: super::color::ring() }
    }
}

/// The focus handle of the control `id` (a tab stop), kept while it is drawn.
pub(crate) fn handle(id: &ElementId, window: &mut Window, cx: &mut App) -> FocusHandle {
    window.use_keyed_state((id.clone(), "focus"), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone()
}

/// A control's focus: in the tab order, with its ring (corners `r`), `bordered` controls with a
/// `ring` border too, and no focus from a pointer click. Needs the element's id.
pub(crate) fn control(e: Stateful<Div>, r: f32, bordered: bool, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    control_tinted(e, r, bordered, Tint::default(), window, cx)
}

/// `control` in other colours (a destructive button's).
pub(crate) fn control_tinted(
    mut e: Stateful<Div>,
    r: f32,
    bordered: bool,
    tint: Tint,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let Some(id) = e.interactivity().element_id.clone() else { return e };
    let h = handle(&id, window, cx);
    let e = e
        .track_focus(&h)
        .key_context("Button")
        // runs before the element's own focus-on-press (same element, later listener, bubble phase)
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
    ringed_face(e, &h, r, bordered, tint, window)
}

fn ringed_face(
    mut e: Stateful<Div>,
    h: &FocusHandle,
    r: f32,
    bordered: bool,
    tint: Tint,
    window: &Window,
) -> Stateful<Div> {
    if !shows(h, window) {
        return e;
    }
    let positioned = e.style().position.is_some();
    // opaque: a button that shows on hover only shows while it has the keys
    e.when(!positioned, |d| d.relative())
        .opacity(1.)
        .when(bordered, |d| d.border_color(tint.edge))
        .child(halo(r, bordered, tint.ring, RING_W))
        .child(ring_mark(h))
}

/// Whether the control `id` (`control`) has the keys with its ring showing.
pub(crate) fn showing(id: &ElementId, window: &mut Window, cx: &mut App) -> bool {
    let h = handle(id, window, cx);
    shows(&h, window)
}

/// `layer` took the focus from `back`: when it closes with the focus inside, `restore` gives it back.
pub(crate) fn took(layer: &FocusHandle, back: Option<FocusHandle>, window: &Window) {
    let Some(back) = back.filter(|b| b != layer) else { return };
    RETURN.with(|r| {
        let mut r = r.borrow_mut();
        // layers no longer drawn here, or whose owner is gone, have closed without needing it
        r.retain(|(l, b)| {
            b.upgrade().is_some()
                && l.upgrade()
                    .is_some_and(|l| l.is_rendered(window) || !b.upgrade().is_some_and(|b| b.is_rendered(window)))
        });
        r.push((layer.downgrade(), back.downgrade()));
    });
}

/// The focus fell off the window (what had it is no longer drawn: a menu closed): back to whoever
/// the latest closed layer took it from, if that is still drawn in this window.
pub(crate) fn restore(window: &mut Window, cx: &mut App) {
    let back = RETURN.with(|r| {
        let mut r = r.borrow_mut();
        let i = r.iter().rposition(|(l, b)| {
            !l.upgrade().is_some_and(|l| l.is_rendered(window)) && b.upgrade().is_some_and(|b| b.is_rendered(window))
        })?;
        r.remove(i).1.upgrade()
    });
    if let Some(back) = back {
        window.focus(&back, cx);
    }
}

/// The keyboard's ↩ click.
pub(crate) fn by_enter(ev: &ClickEvent) -> bool {
    matches!(ev, ClickEvent::Keyboard(KeyboardClickEvent { button: KeyboardButton::Enter, .. }))
}
