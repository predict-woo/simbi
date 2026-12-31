//! What Sparkle asks and tells the app.

use std::cell::{Cell, RefCell};

use block2::{Block, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSError, NSSet, NSString};
use tokio::sync::mpsc;

use crate::Event;

pub(crate) struct State {
    channels: Cell<&'static [&'static str]>,
    events: mpsc::UnboundedSender<Event>,
    holds_relaunch: Cell<bool>,
    /// Relaunches the app. Sparkle handed it over because it had to wait.
    held_relaunch: RefCell<Option<RcBlock<dyn Fn()>>>,
}

define_class!(
    // SAFETY: `NSObject` has no conditions for subclasses, and `Delegate` doesn't implement
    // `Drop`. The methods have the signatures of Sparkle 2's `SPUUpdaterDelegate` and
    // `SPUStandardUserDriverDelegate`, which calls them on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SimbiSparkleDelegate"]
    #[ivars = State]
    pub(crate) struct Delegate;

    impl Delegate {
        #[unsafe(method_id(allowedChannelsForUpdater:))]
        fn allowed_channels(&self, _updater: &AnyObject) -> Retained<NSSet<NSString>> {
            let channels: Vec<_> = self.ivars().channels.get().iter().map(|channel| NSString::from_str(channel)).collect();
            NSSet::from_retained_slice(&channels)
        }

        #[unsafe(method(updater:didFindValidUpdate:))]
        fn found(&self, _updater: &AnyObject, item: &AnyObject) {
            self.tell(Event::Found { version: version_of(item) });
        }

        #[unsafe(method(updaterDidNotFindUpdate:))]
        fn found_nothing(&self, _updater: &AnyObject) {
            self.tell(Event::NothingFound);
        }

        #[unsafe(method(updater:willInstallUpdateOnQuit:immediateInstallationBlock:))]
        fn will_install_on_quit(&self, _updater: &AnyObject, item: &AnyObject, _install: &Block<dyn Fn()>) -> bool {
            self.tell(Event::Downloaded { version: version_of(item) });
            // Sparkle goes on by itself.
            false
        }

        #[unsafe(method(updater:shouldPostponeRelaunchForUpdate:untilInvokingBlock:))]
        fn should_postpone_relaunch(&self, _updater: &AnyObject, item: &AnyObject, relaunch: &Block<dyn Fn()>) -> bool {
            let holds = self.ivars().holds_relaunch.get();
            if holds {
                self.ivars().held_relaunch.replace(Some(relaunch.copy()));
                self.tell(Event::RelaunchHeld { version: version_of(item) });
            }
            holds
        }

        #[unsafe(method(updater:didFinishUpdateCycleForUpdateCheck:error:))]
        fn finished_check(&self, _updater: &AnyObject, _check: isize, _error: Option<&NSError>) {
            self.tell(Event::CheckEnded);
        }

        #[unsafe(method(standardUserDriverWillFinishUpdateSession))]
        fn will_finish_session(&self) {
            self.tell(Event::CheckEnded);
        }

        // Simbi says quietly that there is an update. Sparkle's window is for those who asked.

        #[unsafe(method(supportsGentleScheduledUpdateReminders))]
        fn supports_gentle_reminders(&self) -> bool {
            true
        }

        #[unsafe(method(standardUserDriverShouldHandleShowingScheduledUpdate:andInImmediateFocus:))]
        fn should_show_scheduled_update(&self, _item: &AnyObject, _immediate_focus: bool) -> bool {
            false
        }
    }
);

impl Delegate {
    pub fn new(
        channels: &'static [&'static str],
        events: mpsc::UnboundedSender<Event>,
        main_thread: MainThreadMarker,
    ) -> Retained<Self> {
        let state = State {
            channels: Cell::new(channels),
            events,
            holds_relaunch: Cell::new(false),
            held_relaunch: RefCell::new(None),
        };
        let this = Self::alloc(main_thread).set_ivars(state);
        // SAFETY: `init` of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }

    pub fn set_channels(&self, channels: &'static [&'static str]) {
        self.ivars().channels.set(channels);
    }

    pub fn hold_relaunch(&self, hold: bool) {
        self.ivars().holds_relaunch.set(hold);
    }

    pub fn take_relaunch(&self) -> Option<RcBlock<dyn Fn()>> {
        self.ivars().held_relaunch.take()
    }

    fn tell(&self, event: Event) {
        // Fails when nobody is interested any more.
        _ = self.ivars().events.send(event);
    }
}

/// What the user knows the version by.
fn version_of(item: &AnyObject) -> String {
    // SAFETY: `item` is an `SUAppcastItem`, and this is one of its `NSString` properties.
    let version: Retained<NSString> = unsafe { msg_send![item, displayVersionString] };
    version.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests run on other threads than the main one, so this only checks what Sparkle looks at
    // before it calls anything.
    #[test]
    fn it_answers_everything_that_sparkle_asks() {
        use objc2::{ClassType as _, sel};
        let asked = [
            sel!(allowedChannelsForUpdater:),
            sel!(updater:didFindValidUpdate:),
            sel!(updaterDidNotFindUpdate:),
            sel!(updater:willInstallUpdateOnQuit:immediateInstallationBlock:),
            sel!(updater:shouldPostponeRelaunchForUpdate:untilInvokingBlock:),
            sel!(updater:didFinishUpdateCycleForUpdateCheck:error:),
            sel!(standardUserDriverWillFinishUpdateSession),
            sel!(supportsGentleScheduledUpdateReminders),
            sel!(standardUserDriverShouldHandleShowingScheduledUpdate:andInImmediateFocus:),
        ];
        assert!(asked.iter().all(|question| Delegate::class().responds_to(*question)));
    }
}
