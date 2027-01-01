//! The banner that offers to take notes on a meeting. It floats above all other windows without
//! taking the keys from them.

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Bounds, Context, DisplayId, Entity, FontWeight, Image, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Role, SharedString, Size, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, WindowBounds, WindowKind, WindowOptions, div, img, point, px, size, text,
};
use objc2_core_graphics::{CGDisplayBounds, CGEvent};
use simbi_meetings::App as MeetingApp;

use super::record_new_note;
use crate::app::Simbi;
use crate::meetings::{Meetings, Offered};
use crate::ui::{app_icon, icon_button};

const SIZE: Size<Pixels> = size(px(360.), px(112.));
/// Away from the edges of the screen, like the Mac's own.
const MARGIN: Pixels = px(16.);

/// Shows the banner whenever there is something to offer.
pub fn follow_meetings(meetings: &Entity<Meetings>, cx: &mut App) {
    cx.subscribe(meetings, |_, _: &Offered, cx| show_banner(cx)).detach();
}

fn show_banner(cx: &mut App) {
    let (display_id, bounds) = place(cx).unzip();
    let options = WindowOptions {
        display_id,
        window_bounds: bounds.map(WindowBounds::Windowed),
        titlebar: None,
        focus: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        ..WindowOptions::default()
    };
    let opened = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| MeetingBanner::new(window, cx)));
    cx.spawn(async move |_| {
        if let Err(error) = opened.await {
            tracing::error!("the banner about a meeting can't be shown: {error}");
        }
    })
    .detach();
}

/// The top right corner of the display that the user is working on, going by the pointer.
fn place(cx: &App) -> Option<(DisplayId, Bounds<Pixels>)> {
    let pointer = CGEvent::location(CGEvent::new(None).as_deref());
    let displays = cx.displays();
    let used = displays.iter().find(|display| {
        let area = u32::try_from(u64::from(display.id())).map(|id| CGDisplayBounds(id)).unwrap_or_default();
        (area.origin.x..area.origin.x + area.size.width).contains(&pointer.x)
            && (area.origin.y..area.origin.y + area.size.height).contains(&pointer.y)
    });
    let display = used.cloned().or_else(|| cx.primary_display())?;
    let free = display.visible_bounds();
    Some((display.id(), Bounds::new(free.top_right() + point(-MARGIN - SIZE.width, MARGIN), SIZE)))
}

struct MeetingBanner {
    meetings: Entity<Meetings>,
    app: Option<Offer>,
    _subscription: Subscription,
}

struct Offer {
    app: MeetingApp,
    icon: Option<Arc<Image>>,
}

impl MeetingBanner {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let meetings = Simbi::global(cx).meetings.clone();
        let subscription = cx.observe_in(&meetings, window, |this, _, window, cx| this.refresh(window, cx));
        let mut banner = Self { meetings, app: None, _subscription: subscription };
        banner.refresh(window, cx);
        banner
    }

    /// The offer may have changed, or be over, which it may already be when the window opens.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let offered = self.meetings.read(cx).offered().cloned();
        if offered.is_none() {
            window.remove_window();
        }
        self.app = offered.map(|app| Offer { icon: app_icon(&app.id), app });
        cx.notify();
    }

    fn accept(&mut self, cx: &mut Context<Self>) {
        self.meetings.update(cx, Meetings::withdraw);
        record_new_note(cx);
    }
}

impl Render for MeetingBanner {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let banner = v_flex().id("meeting").size_full().bg(theme.popover).text_color(theme.foreground);
        let Some(Offer { app, icon }) = &self.app else { return banner };
        let question = "Take notes on this meeting?";
        let reason = SharedString::from(format!("{} is using the microphone.", app.name));
        let icon = match icon {
            Some(icon) => img(icon.clone()).size_9().into_any_element(),
            None => Icon::new(IconName::Video).size_9().text_color(theme.muted_foreground).into_any_element(),
        };
        let words = v_flex()
            .flex_1()
            .min_w_0()
            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(text!(question)))
            .child(div().truncate().text_sm().text_color(theme.muted_foreground).child(text!(reason.clone())));
        let dismiss = icon_button("dismiss", IconName::X, "Dismiss")
            .xsmall()
            .on_click(cx.listener(|this, _, _, cx| this.meetings.update(cx, Meetings::withdraw)));
        let never = Button::new("never")
            .ghost()
            .small()
            .label(format!("Never for {}", app.name))
            .on_click(cx.listener(|this, _, _, cx| this.meetings.update(cx, Meetings::ignore_offered)));
        let start = Button::new("start")
            .primary()
            .small()
            .label("Start recording")
            .on_click(cx.listener(|this, _, _, cx| this.accept(cx)));
        banner
            .role(Role::Alert)
            .aria_label(format!("{question} {reason}"))
            .on_hover(cx.listener(|this, is_hovered, _, cx| {
                this.meetings.update(cx, |meetings, cx| meetings.hold(*is_hovered, cx));
            }))
            .p_3()
            .justify_between()
            .child(h_flex().items_start().gap_3().child(icon).child(words).child(dismiss))
            .child(h_flex().justify_end().gap_2().child(never).child(start))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui_kit::{AnyWindowHandle, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext};
    use simbi_core::Settings;

    use super::*;
    use crate::testing::{Spoken, TestApp};

    fn offer(app: &TestApp, cx: &mut TestAppContext) -> AnyWindowHandle {
        cx.update(|cx| follow_meetings(&app.simbi.meetings, cx));
        let zoom = MeetingApp::new("us.zoom.xos", "zoom.us");
        app.simbi.meetings.update(cx, |meetings, cx| meetings.offer(zoom, cx));
        app.settle(cx);
        let [banner] = cx.windows()[..] else { panic!("there is one banner") };
        banner
    }

    /// Goes to a button with these keys and presses it, which takes effect when the key goes up.
    fn press_after(keys: &str, banner: AnyWindowHandle, app: &TestApp, cx: &mut TestAppContext) {
        let mut window = VisualTestContext::from_window(banner, cx);
        window.simulate_keystrokes(keys);
        window.simulate_keystrokes("space");
        window.simulate_event(KeyUpEvent { keystroke: Keystroke::parse("space").unwrap() });
        app.settle(cx);
    }

    #[gpui_kit::test]
    fn the_banner_says_who_is_in_a_meeting_and_can_be_used_with_a_screen_reader(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        let banner = Spoken::in_window(offer(&app, cx), cx);
        assert!(banner.contains("Take notes on this meeting? Zoom is using the microphone."));
        assert_eq!(banner.dead_buttons(), Vec::<String>::new());
    }

    #[gpui_kit::test]
    fn one_click_opens_a_new_note_and_records_into_it(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        let banner = offer(&app, cx);
        // The recording has threads of its own.
        cx.executor().allow_parking();
        press_after("tab tab tab", banner, &app, cx);
        app.wait(Duration::from_secs(1), cx);
        let recorded: Vec<_> = app
            .simbi
            .jobs
            .read_with(cx, |jobs, cx| jobs.recorded(cx).map(|jobs| jobs.note().path().to_owned()).collect());
        assert_eq!(recorded, [app.path("New Note")]);
        let [main] = cx.windows()[..] else { panic!("the banner is gone and the main window is there") };
        assert!(main != banner);
    }

    #[gpui_kit::test]
    fn an_app_can_be_silenced_from_the_banner(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        let banner = offer(&app, cx);
        press_after("tab tab", banner, &app, cx);
        assert!(cx.windows().is_empty());
        assert_eq!(Settings::current(&app.simbi.home).ignored_meeting_apps, ["us.zoom.xos"]);
    }
}
