//! New versions of Simbi: what is known about them, and what the user wants done.

use std::time::Duration;

use gpui_kit::{Context, Entity, SharedString, Subscription, Task};
use simbi_core::updates::{AvailableUpdate, UpdateChannel, UpdateMode, UpdateNotice, may_relaunch};
use simbi_core::{Defaults, Flags, running_version};
use simbi_sparkle::{Event, Sparkle, Switches};
use tokio::sync::mpsc;

use crate::jobs::Jobs;

/// How long the user gets to look at a recording that has just ended, before the update they
/// agreed to relaunches the app.
const GRACE: Duration = Duration::from_secs(3);

pub struct Updates {
    /// `None` in builds that can't update themselves.
    sparkle: Option<Sparkle>,
    defaults: Defaults,
    available: AvailableUpdate,
    mode: UpdateMode,
    channel: UpdateChannel,
    is_checking: bool,
    is_recording: bool,
    /// The user wants the new version, and a recording is in the way.
    relaunch_is_pending: bool,
    relaunch: Option<Task<()>>,
    _events: Option<Task<()>>,
    _jobs_changes: Subscription,
}

impl Updates {
    /// Starts the updater, unless a flag forbids it, and looks for a new version once.
    pub fn new(defaults: Defaults, flags: &Flags, jobs: &Entity<Jobs>, cx: &mut Context<Self>) -> Self {
        let channel = UpdateChannel::load(&defaults);
        let started = if flags.no_sparkle { None } else { start(channel) };
        let made_up = flags.preview.as_ref().and_then(|preview| preview.update.clone());
        let (sparkle, events) = started.unzip();
        let mut updates = Self {
            sparkle,
            defaults,
            available: made_up.map_or(AvailableUpdate::None, |version| AvailableUpdate::Found { version }),
            mode: UpdateMode::default(),
            channel,
            is_checking: false,
            is_recording: false,
            relaunch_is_pending: false,
            relaunch: None,
            _events: events.map(|events| Self::follow(events, cx)),
            _jobs_changes: cx.observe(jobs, |this, jobs, cx| {
                let is_recording = jobs.read(cx).is_saving_sound(cx);
                this.set_recording(is_recording, cx);
            }),
        };
        updates.read_mode();
        if let Some(sparkle) = &updates.sparkle {
            sparkle.check_quietly();
        }
        updates
    }

    fn follow(mut events: mpsc::UnboundedReceiver<Event>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                if this.update(cx, |this, cx| this.handle(event, cx)).is_err() {
                    return;
                }
            }
        })
    }

    fn handle(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Found { version } => self.available = AvailableUpdate::Found { version },
            Event::Downloaded { version } => self.available = AvailableUpdate::Downloaded { version },
            Event::NothingFound => self.available = AvailableUpdate::None,
            Event::RelaunchHeld { version } => {
                self.available = AvailableUpdate::Downloaded { version };
                self.relaunch_is_pending = true;
            }
            Event::CheckEnded => {
                self.is_checking = false;
                self.read_mode();
            }
        }
        cx.notify();
    }

    fn set_recording(&mut self, is_recording: bool, cx: &mut Context<Self>) {
        if self.is_recording == is_recording {
            return;
        }
        self.is_recording = is_recording;
        if let Some(sparkle) = &self.sparkle {
            sparkle.hold_relaunch(!may_relaunch(is_recording));
        }
        self.relaunch = (!is_recording && self.relaunch_is_pending).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(GRACE).await;
                _ = this.update(cx, |this, _| this.sparkle.iter().for_each(Sparkle::relaunch));
            })
        });
        cx.notify();
    }

    /// Sparkle's dialogs can change it too.
    fn read_mode(&mut self) {
        if let Some(sparkle) = &self.sparkle {
            let Switches { checks, downloads } = sparkle.switches();
            self.mode = UpdateMode::from_switches(checks, downloads);
        }
    }

    /// Whether this build can update itself at all.
    pub fn is_supported(&self) -> bool {
        self.sparkle.is_some()
    }

    pub fn notice(&self) -> UpdateNotice {
        self.available.notice(self.mode, self.is_recording, self.relaunch_is_pending)
    }

    /// The running version and how it compares, for the settings.
    pub fn summary(&self) -> SharedString {
        match &self.available {
            _ if !self.is_supported() => "This build doesn't update itself.".into(),
            _ if self.is_checking => "Checking…".into(),
            AvailableUpdate::Found { version } => format!("{version} is available.").into(),
            AvailableUpdate::Downloaded { version } => format!("{version} is ready to install.").into(),
            AvailableUpdate::None => "No newer version is known.".into(),
        }
    }

    /// Looks for a new version, or goes on with the one there is. Sparkle's windows take it
    /// from there.
    pub fn check(&mut self, cx: &mut Context<Self>) {
        if let Some(sparkle) = &self.sparkle {
            self.is_checking = true;
            sparkle.check();
            cx.notify();
        }
    }

    pub fn mode(&self) -> UpdateMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: UpdateMode, cx: &mut Context<Self>) {
        if let Some(sparkle) = &self.sparkle {
            let switches = Switches { checks: mode.checks_automatically(), downloads: mode.downloads_automatically() };
            sparkle.set_switches(switches);
            self.mode = mode;
            cx.notify();
        }
    }

    pub fn channel(&self) -> UpdateChannel {
        self.channel
    }

    /// Shows right away what the other channel has.
    pub fn set_channel(&mut self, channel: UpdateChannel, cx: &mut Context<Self>) {
        channel.save(&self.defaults);
        self.channel = channel;
        if let Some(sparkle) = &self.sparkle {
            sparkle.set_channels(channel.allowed_tags());
            sparkle.check_quietly();
        }
        cx.notify();
    }
}

fn start(channel: UpdateChannel) -> Option<(Sparkle, mpsc::UnboundedReceiver<Event>)> {
    match Sparkle::start(channel.allowed_tags()) {
        Ok(started) => Some(started),
        // Development builds don't have it.
        Err(error) => {
            tracing::info!("Simbi won't update itself: {error}");
            None
        }
    }
}

/// What the running app is called, with its version if it has one.
pub fn app_name() -> SharedString {
    running_version().map_or_else(|| "Simbi, development build".into(), |version| format!("Simbi {version}").into())
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::testing::TestApp;

    #[gpui_kit::test]
    fn an_update_the_user_agreed_to_waits_for_the_recording(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        let updates = app.simbi.updates.clone();
        let version = || "2.0.0".to_owned();
        updates.update(cx, |updates, cx| {
            updates.handle(Event::Found { version: version() }, cx);
            assert_eq!(updates.notice(), UpdateNotice::Available { version: version() });

            updates.set_recording(true, cx);
            assert_eq!(updates.notice(), UpdateNotice::Hidden);
            updates.handle(Event::RelaunchHeld { version: version() }, cx);
            assert_eq!(updates.notice(), UpdateNotice::WaitingForRecording { version: version() });

            assert!(updates.relaunch.is_none());
            updates.set_recording(false, cx);
            assert!(updates.relaunch.is_some());
        });
    }

    #[gpui_kit::test]
    fn another_recording_puts_the_relaunch_off_again(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        app.simbi.updates.update(cx, |updates, cx| {
            updates.set_recording(true, cx);
            updates.handle(Event::RelaunchHeld { version: "2.0.0".into() }, cx);
            updates.set_recording(false, cx);
            updates.set_recording(true, cx);
            assert!(updates.relaunch.is_none());
        });
    }
}
