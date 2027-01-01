//! Calendar: shadcn's `Calendar` (Base UI version, react-day-picker) as a month grid. The
//! month centered on a 32 px caption between two ghost arrows (`buttonVariant="ghost"`,
//! `size-(--cell-size)` 32), weekday heads in muted 12.8 px, day cells 32 px rounded as a
//! button (DayButton: Button ghost `size="icon"`): the picked day on primary, today on
//! `muted` under `foreground`, other months' days muted, a ghost's hover (`muted`,
//! `muted/50` in the dark; a step up on a dark popover: DESIGN_SYSTEM.md, C). The grid is
//! one tab stop, react-day-picker's: the arrows walk the days (a day of another month
//! turns the month), PageUp / PageDown a month, Home / End the week's ends, ↩ / space pick;
//! the focused day wears the ring.
//! Weeks start on Sunday, as shadcn's do (`monday_first` for a surface that
//! always started on Monday); six of them always (`fixedWeeks`), so the popover
//! keeps its height from month to month. Stateless: the shown month and the
//! picked day come in, picks and month changes go out through callbacks, on
//! the press (a popover that closes on a press elsewhere never sees the click).

use super::{Button, ButtonSize, Pointer, color, geo};
use gpui::{prelude::FluentBuilder, *};
use std::rc::Rc;

/// A day: (year, month 1–12, day).
pub(crate) type Day = (i64, u32, u32);

/// Day of the month after `days` days since 1970-01-01.
fn from_days(days: i64) -> Day {
    let (y, m, d, ..) = fdl_core::time::civil((days * 86_400 - fdl_core::time::local_offset()).max(0) as u64);
    (y, m, d)
}

/// Today, here.
pub(crate) fn today() -> Day {
    let (y, m, d, ..) = fdl_core::time::civil(fdl_core::time::now());
    (y, m, d)
}

/// The month `by` months from (year, month).
pub(crate) fn step(year: i64, month: u32, by: i32) -> (i64, u32) {
    let k = year * 12 + i64::from(month) - 1 + i64::from(by);
    (k.div_euclid(12), k.rem_euclid(12) as u32 + 1)
}

/// `--cell-size`: `spacing(8)`, the days, the arrows and the caption's height.
const CELL: f32 = 32.;

type Pick = Rc<dyn Fn(Day, &mut Window, &mut App)>;
type Nav = Rc<dyn Fn(i64, u32, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct Calendar {
    id: SharedString,
    month: (i64, u32),
    selected: Option<Day>,
    on_pick: Option<Pick>,
    on_month: Option<Nav>,
}

impl Calendar {
    /// The calendar showing `month` (year, 1–12).
    pub(crate) fn new(id: impl Into<SharedString>, year: i64, month: u32) -> Self {
        Self { id: id.into(), month: (year, month), selected: None, on_pick: None, on_month: None }
    }
    pub(crate) fn selected(mut self, d: Option<Day>) -> Self {
        self.selected = d;
        self
    }
    /// A day clicked (another month's too).
    pub(crate) fn on_pick(mut self, f: impl Fn(Day, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(f));
        self
    }
    /// An arrow clicked: the month to show.
    pub(crate) fn on_month(mut self, f: impl Fn(i64, u32, &mut Window, &mut App) + 'static) -> Self {
        self.on_month = Some(Rc::new(f));
        self
    }
}

/// The days in (year, month).
fn days_in(y: i64, m: u32) -> u32 {
    let (ny, nm) = step(y, m, 1);
    (fdl_core::time::days_from_civil(ny, nm, 1) - fdl_core::time::days_from_civil(y, m, 1)) as u32
}
fn days(d: Day) -> i64 {
    fdl_core::time::days_from_civil(d.0, d.1, d.2)
}

impl RenderOnce for Calendar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (vy, vm) = self.month;
        let today = today();
        let first = fdl_core::time::days_from_civil(vy, vm, 1);
        // `weekday` counts from Monday
        let col = move |d: Day| (fdl_core::time::weekday(d.0, d.1, d.2) + 1) % 7;
        let start = first - i64::from(col((vy, vm, 1)));
        let id = self.id.clone();
        // the grid's one tab stop, and the day it is on: kept while in the month shown, else the
        // picked day there, else today there, else the 1st
        let gid = ElementId::from(SharedString::from(format!("{id}-grid")));
        let focus = super::focus::handle(&gid, window, cx);
        let kept = window.use_keyed_state((gid.clone(), "day"), cx, |_, _| None::<Day>);
        let here = |d: &Day| (d.0, d.1) == (vy, vm);
        let cur = (*kept.read(cx))
            .filter(here)
            .or(self.selected.filter(here))
            .or(Some(today).filter(here))
            .unwrap_or((vy, vm, 1));
        let ringed = super::focus::shows(&focus, window);
        let arrow = |key: &str, glyph: &'static str, by: i32| {
            let nav = self.on_month.clone();
            Button::ghost(SharedString::from(format!("{id}-{key}"))).sized(ButtonSize::Sm).icon(glyph).on_mouse_down(
                MouseButton::Left,
                move |_, window, cx| {
                    cx.stop_propagation();
                    let (y, m) = step(vy, vm, by);
                    if let Some(f) = &nav {
                        f(y, m, window, cx)
                    }
                },
            )
        };
        let caption = div()
            .relative()
            .h(px(CELL))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color::foreground())
                    .child(format!("{} {vy}", month_name(vm))),
            )
            .child(div().absolute().left_0().child(arrow("prev", "chevron-left", -1)))
            .child(div().absolute().right_0().child(arrow("next", "chevron-right", 1)));
        let en = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
        let r = geo().button_r;
        let (ghost_hover, ghost_on) = super::toolbar::ghost_fills(false);
        let keys = {
            let (kept, nav, pick) = (kept.clone(), self.on_month.clone(), self.on_pick.clone());
            move |ev: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                let m = ev.keystroke.modifiers;
                if m.control || m.platform || m.alt || m.function {
                    return;
                }
                let n = days(cur);
                let month = |by: i32| {
                    let (y, m) = step(cur.0, cur.1, by);
                    days((y, m, cur.2.min(days_in(y, m))))
                };
                let to = match ev.keystroke.key.as_str() {
                    "left" => n - 1,
                    "right" => n + 1,
                    "up" => n - 7,
                    "down" => n + 7,
                    "home" => n - i64::from(col(cur)),
                    "end" => n + 6 - i64::from(col(cur)),
                    // ⇧ a year, as react-day-picker's
                    "pageup" => month(if m.shift { -12 } else { -1 }),
                    "pagedown" => month(if m.shift { 12 } else { 1 }),
                    "enter" | "space" => {
                        if let Some(f) = &pick {
                            f(cur, window, cx)
                        }
                        cx.stop_propagation();
                        return;
                    }
                    _ => return,
                };
                let d = from_days(to);
                kept.update(cx, |k, _| *k = Some(d));
                if (d.0, d.1) != (vy, vm)
                    && let Some(f) = &nav
                {
                    f(d.0, d.1, window, cx)
                }
                window.refresh();
                cx.stop_propagation();
            }
        };
        let mut grid =
            div().id(gid).track_focus(&focus).on_key_down(keys).mt(px(16.)).flex().flex_col().gap(px(8.)).child(
                div().flex().children((0..7).map(|i| {
                    div()
                        .w(px(32.))
                        .flex()
                        .justify_center()
                        .text_size(px(12.8))
                        .text_color(color::muted_foreground())
                        .h(px(18.))
                        .items_center()
                        .child(en[i])
                })),
            );
        for w in 0..6 {
            let mut row = div().flex();
            for c in 0..7 {
                let day = from_days(start + w * 7 + c);
                let (on, now, outside) = (self.selected == Some(day), day == today, (day.0, day.1) != (vy, vm));
                let (pick, kept) = (self.on_pick.clone(), kept.clone());
                row = row.child(
                    div()
                        .id(SharedString::from(format!("{id}-{}-{}-{}", day.0, day.1, day.2)))
                        .size(px(CELL))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(r))
                        .text_size(px(14.))
                        .cursor_control()
                        .text_color(if on {
                            color::primary_foreground()
                        } else if outside {
                            color::muted_foreground()
                        } else {
                            color::foreground()
                        })
                        .when(on, |d| d.bg(color::primary()))
                        // `today`: `bg-muted text-foreground`, as a ghost that is on
                        .when(now && !on, |d| d.bg(ghost_on).text_color(color::foreground()))
                        .when(!on, |d| d.hover(move |s| s.bg(if now { ghost_on } else { ghost_hover })))
                        .when(ringed && day == cur, |d| d.relative().child(super::focus::ring(r)))
                        .child(day.2.to_string())
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            kept.update(cx, |k, _| *k = Some(day));
                            if let Some(f) = &pick {
                                f(day, window, cx)
                            }
                        }),
                );
            }
            grid = grid.child(row);
        }
        div().id(self.id).p(px(12.)).flex().flex_col().child(caption).child(grid)
    }
}

fn month_name(m: u32) -> &'static str {
    [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ][(m.clamp(1, 12) - 1) as usize]
}
