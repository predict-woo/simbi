//! Offers to take notes when a meeting seems to have started.

use std::time::Duration;

use gpui_kit::{Context, Entity, EventEmitter, Subscription, Task};
use simbi_audio::MicrophoneUse;
use simbi_meetings::{App as MeetingApp, Detection};

use crate::follow::follow;
use crate::jobs::Jobs;
use crate::settings::SettingsStore;

/// How long an offer stands. Whoever is in a meeting has other things to look at first.
const PATIENCE: Duration = Duration::from_secs(30);

pub struct Meetings {
    settings: Entity<SettingsStore>,
    jobs: Entity<Jobs>,
    detection: Detection,
    offered: Option<MeetingApp>,
    /// Exists while the user wants to hear about meetings.
    watched: Option<(MicrophoneUse, Task<()>)>,
    /// Waits until an app has used the microphone for long enough.
    due: Option<Task<()>>,
    expiry: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// There is an offer where there was none.
pub struct Offered;

impl EventEmitter<Offered> for Meetings {}

impl Meetings {
    /// Nothing is watched before [`Self::watch`].
    pub fn new(settings: Entity<SettingsStore>, jobs: Entity<Jobs>, cx: &mut Context<Self>) -> Self {
        let recordings = cx.observe(&jobs, |this, _, cx| {
            if this.offered.is_some() && this.is_recording(cx) {
                this.withdraw(cx);
            }
        });
        Self {
            settings,
            jobs,
            detection: Detection::default(),
            offered: None,
            watched: None,
            due: None,
            expiry: None,
            _subscriptions: vec![recordings],
        }
    }

    /// Looks out for meetings as long as the settings want it.
    pub fn watch(&mut self, cx: &mut Context<Self>) {
        let settings = cx.observe(&self.settings, |this, _, cx| this.follow_settings(cx));
        self._subscriptions.push(settings);
        self.follow_settings(cx);
    }

    fn follow_settings(&mut self, cx: &mut Context<Self>) {
        let is_wanted = self.settings.read(cx).current().meeting_alerts_enabled;
        if is_wanted == self.watched.is_some() {
            return;
        }
        if is_wanted {
            let used = MicrophoneUse::watch();
            let following = follow(used.processes(), Self::microphone_used_by_processes, cx);
            self.watched = Some((used, following));
        } else {
            (self.watched, self.due, self.detection) = (None, None, Detection::default());
            self.withdraw(cx);
        }
    }

    fn microphone_used_by_processes(&mut self, processes: Vec<i32>, cx: &mut Context<Self>) {
        let mut apps = Vec::new();
        for app in processes.into_iter().filter_map(MeetingApp::using) {
            if !apps.contains(&app) {
                apps.push(app);
            }
        }
        self.microphone_used_by(&apps, cx);
    }

    fn microphone_used_by(&mut self, apps: &[MeetingApp], cx: &mut Context<Self>) {
        let names: Vec<_> = apps.iter().map(|app| &app.id).collect();
        tracing::info!("the microphone is used by {names:?}");
        let ignored = &self.settings.read(cx).current().ignored_meeting_apps;
        self.detection.microphone_used_by(apps, ignored, cx.background_executor().now());
        self.wait(cx);
    }

    fn wait(&mut self, cx: &mut Context<Self>) {
        self.due = self.detection.next_deadline().map(|deadline| {
            cx.spawn(async move |this, cx| {
                let executor = cx.background_executor();
                executor.timer(deadline.saturating_duration_since(executor.now())).await;
                _ = this.update(cx, |this, cx| {
                    if let Some(app) = this.detection.due(cx.background_executor().now()) {
                        this.offer(app, cx);
                    }
                    this.wait(cx);
                });
            })
        });
    }

    /// Asks the user whether to take notes on a meeting in `app`, unless a recording is running.
    pub fn offer(&mut self, app: MeetingApp, cx: &mut Context<Self>) {
        if self.is_recording(cx) {
            return;
        }
        let is_first = self.offered.replace(app).is_none();
        self.hold(false, cx);
        if is_first {
            cx.emit(Offered);
        }
        cx.notify();
    }

    pub fn offered(&self) -> Option<&MeetingApp> {
        self.offered.as_ref()
    }

    /// The user is looking at the offer, so that it won't go away, or has stopped to.
    pub fn hold(&mut self, is_held: bool, cx: &mut Context<Self>) {
        self.expiry = (self.offered.is_some() && !is_held).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PATIENCE).await;
                _ = this.update(cx, Self::withdraw);
            })
        });
    }

    /// The offer has been answered, or is of no use any more.
    pub fn withdraw(&mut self, cx: &mut Context<Self>) {
        self.expiry = None;
        if self.offered.take().is_some() {
            cx.notify();
        }
    }

    /// Never asks again when this app is in a meeting.
    pub fn ignore_offered(&mut self, cx: &mut Context<Self>) {
        if let Some(app) = self.offered.clone() {
            self.settings.update(cx, |settings, cx| {
                settings.update(|settings| settings.ignored_meeting_apps.push(app.id), cx);
            });
        }
        self.withdraw(cx);
    }

    fn is_recording(&self, cx: &gpui_kit::App) -> bool {
        self.jobs.read(cx).recorded(cx).next().is_some()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use simbi_core::Settings;

    use super::*;
    use crate::jobs::Recorder;
    use crate::testing::TestApp;

    fn zoom() -> MeetingApp {
        MeetingApp::new("us.zoom.xos", "zoom.us")
    }

    fn use_microphone(apps: &[MeetingApp], app: &TestApp, cx: &mut TestAppContext) {
        app.simbi.meetings.update(cx, |meetings, cx| meetings.microphone_used_by(apps, cx));
        cx.run_until_parked();
    }

    fn pass(seconds: u64, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_secs(seconds));
        cx.run_until_parked();
    }

    fn offered(app: &TestApp, cx: &mut TestAppContext) -> Option<String> {
        app.simbi.meetings.read_with(cx, |meetings, _| meetings.offered().map(|app| app.name.clone()))
    }

    #[gpui_kit::test]
    fn an_offer_comes_soon_after_a_meeting_starts_and_goes_by_itself(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        use_microphone(&[zoom()], &app, cx);
        pass(2, cx);
        assert_eq!(offered(&app, cx), None);
        pass(1, cx);
        assert_eq!(offered(&app, cx).as_deref(), Some("Zoom"));
        pass(PATIENCE.as_secs(), cx);
        assert_eq!(offered(&app, cx), None);
    }

    #[gpui_kit::test]
    fn an_offer_waits_while_the_user_looks_at_it(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        let meetings = app.simbi.meetings.clone();
        meetings.update(cx, |meetings, cx| meetings.offer(zoom(), cx));
        meetings.update(cx, |meetings, cx| meetings.hold(true, cx));
        pass(2 * PATIENCE.as_secs(), cx);
        assert!(offered(&app, cx).is_some());
        meetings.update(cx, |meetings, cx| meetings.hold(false, cx));
        pass(PATIENCE.as_secs(), cx);
        assert_eq!(offered(&app, cx), None);
    }

    #[gpui_kit::test]
    fn nobody_is_asked_about_a_meeting_that_is_being_recorded(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        let note = app.add_note("Standup", cx);
        app.simbi.meetings.update(cx, |meetings, cx| meetings.offer(zoom(), cx));
        let recorder = app.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx).read(cx).recorder().clone());
        recorder.update(cx, Recorder::start);
        cx.run_until_parked();
        assert_eq!(offered(&app, cx), None, "the offer is withdrawn");

        use_microphone(&[zoom()], &app, cx);
        pass(3, cx);
        assert_eq!(offered(&app, cx), None);
    }

    #[gpui_kit::test]
    fn an_ignored_app_is_remembered(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        app.simbi.meetings.update(cx, |meetings, cx| {
            meetings.offer(zoom(), cx);
            meetings.ignore_offered(cx);
        });
        assert_eq!(offered(&app, cx), None);
        assert_eq!(Settings::current(&app.simbi.home).ignored_meeting_apps, ["us.zoom.xos"]);

        use_microphone(&[zoom()], &app, cx);
        pass(60, cx);
        assert_eq!(offered(&app, cx), None);
    }
}
