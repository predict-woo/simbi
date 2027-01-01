//! The tooltip (shadcn's, with an arrow): what a control says when hovered or reached with Tab, and
//! its keys. GPUI Kit's `TooltipOverlay` (gpui-base, Base UI's `Tooltip`) shows it, one at a time in
//! each window, in a layer of the window's root (`TipLayer`, a `Root` plugin), placed by its
//! positioner (the preferred side, flipped where there is no room, kept inside the window); Quiet
//! draws the bubble, its arrow at the trigger.

use super::ui_text::ui_text;
use crate::theme;
use gpui::*;
use gpui_base::{Placement, Root, RootPlugin, TooltipDefaults, TooltipOverlay, TooltipRequest};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

/// The bubble: shadcn's tooltip (`tip_bg`) with an arrow at the trigger `anchor`.
struct Bubble {
    label: SharedString,
    anchor: Bounds<Pixels>,
}

#[cfg(test)]
thread_local! {
    /// Where the last bubble was painted (the behaviour contracts' tooltip driver, `design::contract`).
    pub(crate) static TIP_AT: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

thread_local! {
    /// The trigger last pressed (its bounds), whose tooltip stays hidden until the pointer leaves it.
    static TIP_PRESSED: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
    /// The trigger whose tooltip is up, and its life: gone once the trigger is drawn no more.
    static SHOWN: RefCell<Option<Weak<()>>> = const { RefCell::new(None) };
    /// The trigger whose tooltip the keyboard's ring brought up (`focus::ringed`).
    static FOCUS_TIP: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

/// Preferred side: chrome shows tooltips below, document controls above,
/// menu items to the right. Flipped when there is no room.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum TipSide {
    Below,
    Above,
    Right,
}

/// shadcn's `TooltipContent` `sideOffset=4` (Base UI measures it to the bubble; the 10pt arrow,
/// `size-2.5` turned 45°, sticks out about as far, its tip at the trigger).
pub(crate) const TIP_GAP: f32 = 4.;
/// Between a line's text and its key caps (`gap-1.5`), and a key cap's height (`Kbd` h-5).
pub(crate) const TIP_KBD_GAP: f32 = 6.;
pub(crate) const TIP_KBD_H: f32 = 20.;
/// Splits a tooltip's text from its shortcut (`TipExt::tip`, `doc_tip`): the shortcut shows as key
/// caps after the text (shadcn's tooltip with a `Kbd`).
pub(crate) const TIP_KEYS: char = '\u{1f}';
pub(crate) const TIP_ARROW: f32 = 5.;
pub(crate) const TIP_LINE: f32 = 16.;
/// shadcn's tooltip: `foreground` under `background` text (inverted in the dark), `rounded-md`,
/// px-3 py-1.5, text-xs.
pub(crate) fn tip_bg() -> Hsla {
    crate::design::color::foreground()
}

impl Render for Bubble {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.label.is_empty() {
            return div().into_any_element();
        }
        let lines: Vec<SharedString> = self.label.split('\n').map(|l| SharedString::from(l.to_string())).collect();
        let g = crate::design::geo();
        // a line's text, and its shortcut's keys ("⌘ + B": ⌘, B)
        let split = |l: &SharedString| -> (SharedString, Vec<SharedString>) {
            match l.split_once(TIP_KEYS) {
                Some((t, k)) => (
                    t.to_string().into(),
                    k.split(" + ")
                        .map(|k| SharedString::from(k.trim().to_string()))
                        .filter(|k| !k.is_empty())
                        .collect(),
                ),
                None => (l.clone(), vec![]),
            }
        };
        let keyed = lines.iter().any(|l| l.contains(TIP_KEYS));
        // `Kbd` in a tooltip: `bg-background/20 text-background` (`/10` in the dark), `rounded-sm`, px-1, text-xs medium
        let cap = |k: SharedString| {
            div()
                .flex_none()
                .h(px(TIP_KBD_H))
                .min_w(px(TIP_KBD_H))
                .px(px(4.))
                .rounded(px(g.menu_row_r))
                .flex()
                .items_center()
                .justify_center()
                .bg(crate::design::color::background().opacity(if theme::dark() { 0.1 } else { 0.2 }))
                .font_weight(FontWeight::MEDIUM)
                .child(k)
        };
        let row = |l: &SharedString| {
            let (t, keys) = split(l);
            if keys.is_empty() {
                return div().child(ui_text(t));
            }
            div()
                .flex()
                .items_center()
                .gap(px(TIP_KBD_GAP))
                .child(ui_text(t))
                .child(div().flex().gap(px(4.)).children(keys.into_iter().map(cap)))
        };
        let anchor = self.anchor;
        let bubble = div()
            .relative()
            .pl(px(g.tip_px))
            // `has-data-[slot=kbd]:pr-1.5`
            .pr(px(if keyed { TIP_KBD_GAP } else { g.tip_px }))
            .py(px(g.tip_py))
            .rounded(px(g.tip_r))
            .bg(tip_bg())
            .text_color(crate::design::color::background())
            .text_size(px(g.text_xs))
            .line_height(px(TIP_LINE))
            .font_family(theme::UI_FONT)
            .whitespace_nowrap()
            .flex()
            .flex_col()
            .children(lines.iter().map(row))
            // the arrow at the trigger, on whichever side the positioner put the bubble
            .child(canvas(|_, _, _| {}, move |b, _, window, _| arrow(b, anchor, window)).absolute().inset_0());
        #[cfg(test)]
        let bubble = bubble.child(canvas(|b, _, _| TIP_AT.set(Some(b)), |_, _, _, _| {}).absolute().inset_0());
        // `.cn-tooltip-content`: fades in over 150ms, 8 in from the trigger's side (`design::motion`)
        crate::design::motion::Enter::new("tip-enter", bubble, crate::design::motion::TIP)
            .toward(anchor.center())
            .into_any_element()
    }
}

/// The bubble's arrow (`size-2.5` turned 45°, its tip at the trigger): on the bubble's edge facing
/// `anchor`, across from its middle as far as the bubble's corners let it.
fn arrow(b: Bounds<Pixels>, anchor: Bounds<Pixels>, window: &mut Window) {
    let s = px(TIP_ARROW);
    let mut p = PathBuilder::fill();
    let (below, above) = (b.top() >= anchor.bottom() - px(1.), b.bottom() <= anchor.top() + px(1.));
    if below || above {
        let tip_x = anchor.center().x.max(b.left() + px(10.)).min(b.right() - px(10.));
        let (base, apex) = if below { (b.top(), b.top() - s) } else { (b.bottom(), b.bottom() + s) };
        p.move_to(point(tip_x - s, base));
        p.line_to(point(tip_x - px(0.8), apex + (base - apex) * 0.12));
        p.line_to(point(tip_x + px(0.8), apex + (base - apex) * 0.12));
        p.line_to(point(tip_x + s, base));
    } else {
        let tip_y = anchor.center().y.max(b.top() + px(10.)).min(b.bottom() - px(10.));
        let (x, d) = if b.left() >= anchor.center().x { (b.left(), -1.) } else { (b.right(), 1.) };
        p.move_to(point(x, tip_y - s));
        p.line_to(point(x + s * 0.88 * d, tip_y - px(0.8)));
        p.line_to(point(x + s * 0.88 * d, tip_y + px(0.8)));
        p.line_to(point(x, tip_y + s));
    }
    p.close();
    if let Ok(path) = p.build() {
        window.paint_path(path, tip_bg());
    }
}

/// The window's tooltip layer: GPUI Kit's overlay, a plugin of the window's `Root`.
struct TipLayer(Entity<TooltipOverlay>);
impl Render for TipLayer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}
impl RootPlugin for TipLayer {
    fn prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // its trigger is drawn no more (a click took it away); the ring going on from it is the
        // trigger's to see (`tip_with`): the ring's place is known while the window draws
        let gone = SHOWN.with(|s| s.borrow().as_ref().is_some_and(|life| life.upgrade().is_none()));
        if gone {
            window.defer(cx, hide);
        }
    }
}

/// The tooltip's timing and its layer in every window (`kit::init`): shadcn's `TooltipProvider`
/// `delayDuration = 0`, closed as the pointer leaves (no grace), not sliding from trigger to trigger.
pub(crate) fn install(cx: &mut App) {
    TooltipDefaults::new()
        .with_show_delay(Duration::ZERO)
        .with_grace_period(Duration::ZERO)
        .with_move_transition(false)
        .install(cx);
    Root::register_plugin::<TipLayer>(cx, |_, cx| TipLayer(cx.new(|_| TooltipOverlay::new())));
}

fn overlay(window: &Window, cx: &App) -> Option<Entity<TooltipOverlay>> {
    let root = window.root::<Root>().flatten()?;
    Some(root.read(cx).plugin::<TipLayer>()?.read(cx).0.clone())
}

/// Shows `label` for the trigger at `b`, on `side` of it.
fn show(label: SharedString, b: Bounds<Pixels>, side: TipSide, life: Weak<()>, window: &mut Window, cx: &mut App) {
    let Some(o) = overlay(window, cx) else { return };
    SHOWN.with(|s| *s.borrow_mut() = Some(life));
    // one bubble for as long as it is up: the overlay builds its view every frame, and the
    // bubble's entrance runs on the view's own state
    let view: AnyView = cx.new(|_| Bubble { label, anchor: b }).into();
    let placement = match side {
        TipSide::Below => Placement::Bottom,
        TipSide::Above => Placement::Top,
        TipSide::Right => Placement::Right,
    };
    let request = TooltipRequest::new(b, move |_, _| view.clone()).with_placement(placement).with_offset(px(TIP_GAP));
    o.update(cx, |o, cx| o.request_show(request, window, cx));
}

fn hide(window: &mut Window, cx: &mut App) {
    SHOWN.with(|s| s.borrow_mut().take());
    FOCUS_TIP.set(None);
    if let Some(o) = overlay(window, cx) {
        o.update(cx, |o, cx| o.hide(cx));
    }
}

// A folder card lifts its buttons during hover. The element survives the move, its bounds change.
fn shown_for(life: &Weak<()>) -> bool {
    SHOWN.with(|s| s.borrow().as_ref().is_some_and(|shown| shown.ptr_eq(life)))
}

/// Tooltip anchored on the element rather than the mouse.
pub(crate) trait TipExt: Sized {
    /// Window chrome: below, the shortcut's keys as key caps after the text ("Show panel ⌘ ⌥ B",
    /// shadcn's tooltip with a `Kbd`).
    fn tip(self, text: &str, keys: Option<&str>) -> Self {
        let label = match keys {
            Some(k) => format!("{text}{TIP_KEYS}{k}"),
            None => text.to_string(),
        };
        self.tip_label(label, TipSide::Below)
    }
    /// Document controls: above, in the editor's shortcut format
    /// ("Bold (⌘ + B)"), optionally with a "Markdown: …" second line.
    fn tip_above(self, text: &str, keys: Option<&str>) -> Self {
        self.tip_label(doc_tip(text, keys, None), TipSide::Above)
    }
    fn tip_md(self, text: &str, keys: Option<&str>, md: Option<&str>) -> Self {
        self.tip_label(doc_tip(text, keys, md), TipSide::Above)
    }
    fn tip_label(self, label: String, side: TipSide) -> Self;
}

/// "Name" with its keys as key caps (`TIP_KEYS`), plus an optional "Markdown: …" line.
pub(crate) fn doc_tip(text: &str, keys: Option<&str>, md: Option<&str>) -> String {
    let mut s = match keys {
        Some(k) => format!("{text}{TIP_KEYS}{k}"),
        None => text.to_string(),
    };
    if let Some(m) = md {
        s.push_str("\nMarkdown: ");
        s.push_str(m);
    }
    s
}

impl TipExt for Stateful<Div> {
    fn tip_label(self, label: String, side: TipSide) -> Self {
        let label = SharedString::from(label);
        tip_with(self, side, move |_| Some(label.clone()))
    }
}

/// The whole of a text cut short with an ellipsis (a table cell's that doesn't wrap), below `el`
/// while the pointer is on it: only when `cut` says it was cut (`UiText::cut`), broken into lines
/// at most `CUT_TIP_W` wide, at most `CUT_TIP_LINES` of them.
pub(crate) fn tip_cut_text(el: Stateful<Div>, text: SharedString, cut: impl Fn() -> bool + 'static) -> Stateful<Div> {
    tip_cut_text_lines(el, text, CUT_TIP_LINES, cut)
}

pub(crate) fn tip_cut_text_lines(
    el: Stateful<Div>,
    text: SharedString,
    limit: usize,
    cut: impl Fn() -> bool + 'static,
) -> Stateful<Div> {
    tip_with(el, TipSide::Below, move |window| {
        if !cut() {
            return None;
        }
        let mut wrap = window.text_system().line_wrapper(font(theme::UI_FONT), px(crate::design::geo().text_xs));
        let mut lines = vec![];
        let text =
            if text.contains('\r') { text.replace("\r\n", "\n").replace('\r', "\n").into() } else { text.clone() };
        for para in text.split('\n') {
            let mut at = 0;
            for b in wrap.wrap_line(&[LineFragment::text(para)], px(CUT_TIP_W), IndentAdjustment::NoIndent) {
                lines.push(para[at..b.ix].trim_end().to_string());
                at = b.ix;
            }
            lines.push(para[at..].to_string());
        }
        if lines.len() > limit {
            lines.truncate(limit);
            lines.last_mut().unwrap().push('…');
        }
        Some(lines.join("\n").into())
    })
}
pub(crate) const CUT_TIP_W: f32 = 320.;
pub(crate) const CUT_TIP_LINES: usize = 12;

/// A tooltip anchored on `el`, with the label `label` gives when it is about to show (none: no tooltip).
pub(crate) fn tip_with(
    el: Stateful<Div>,
    side: TipSide,
    label: impl Fn(&mut Window) -> Option<SharedString> + 'static,
) -> Stateful<Div> {
    // where the trigger was painted, and its life (dropped by GPUI after a frame without it)
    let at = Rc::new(Cell::new(None::<(Bounds<Pixels>, Weak<()>)>));
    let (record, press, hover) = (at.clone(), at.clone(), at.clone());
    let label = Rc::new(label);
    let keyed = label.clone();
    el.child(
        canvas(
            move |b, window, cx| {
                let id = window.with_global_id("tip-trigger".into(), |id, _| id.clone());
                let life = window.with_element_state(&id, |s: Option<Rc<()>>, _| {
                    let s = s.unwrap_or_default();
                    (Rc::downgrade(&s), s)
                });
                record.set(Some((b, life.clone())));
                // Radix closes a trigger's tooltip on pointerdown and keeps it closed until the pointer
                // leaves, so a menu opened by the press isn't covered by it.
                if TIP_PRESSED.get() == Some(b) && !b.contains(&window.mouse_position()) {
                    TIP_PRESSED.set(None);
                }
                // the keyboard's ring on the trigger (Tab): its tooltip shows too, unless the pointer's does;
                // the ring gone on, it goes
                let ringed = super::focus::ringed(window) == Some(b);
                if !ringed && FOCUS_TIP.get() == Some(b) {
                    FOCUS_TIP.set(None);
                    window.defer(cx, hide);
                }
                if ringed
                    && !b.contains(&window.mouse_position())
                    && FOCUS_TIP.get() != Some(b)
                    && let Some(text) = keyed(window).filter(|t| !t.is_empty())
                {
                    FOCUS_TIP.set(Some(b));
                    window.defer(cx, move |window, cx| show(text, b, side, life, window, cx));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
    )
    .capture_any_mouse_down(move |_, window, cx| {
        let Some((b, life)) = press.take_bounds() else { return };
        TIP_PRESSED.set(Some(b));
        if shown_for(&life) {
            hide(window, cx);
        }
    })
    // on a layer of its own: an element takes one hover listener, and that one is the caller's
    .child(div().id("tip-hover").absolute().inset_0().on_hover(move |on, window, cx| {
        let Some((b, life)) = hover.take_bounds() else { return };
        // hover listeners run in reverse paint order: the next trigger may have shown its own
        if !*on {
            if shown_for(&life) {
                hide(window, cx);
            }
            return;
        }
        if TIP_PRESSED.get() == Some(b) {
            return;
        }
        let Some(text) = label(window).filter(|t| !t.is_empty()) else { return };
        FOCUS_TIP.set(None);
        show(text, b, side, life, window, cx);
    }))
}

/// The trigger's last painted bounds and life, left in place.
trait TakeBounds {
    fn take_bounds(&self) -> Option<(Bounds<Pixels>, Weak<()>)>;
}
impl TakeBounds for Cell<Option<(Bounds<Pixels>, Weak<()>)>> {
    fn take_bounds(&self) -> Option<(Bounds<Pixels>, Weak<()>)> {
        let v = self.take();
        self.set(v.clone());
        v
    }
}
