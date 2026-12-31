//! [Sparkle](https://sparkle-project.org), which updates every installed copy of Simbi.
//!
//! The framework is loaded from the app's bundle when it starts, so nothing links to it, and
//! a build outside a bundle simply has no updater. When to bother the user is decided
//! elsewhere (`simbi_core::updates`).

mod delegate;

use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{MainThreadMarker, msg_send};
use objc2_foundation::{NSBundle, NSRunLoop, NSString};
use tokio::sync::mpsc;

use delegate::Delegate;

/// Something Sparkle found out or did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// There is a new version.
    Found { version: String },
    /// It is downloaded and gets installed when the app quits.
    Downloaded { version: String },
    /// This version is the latest.
    NothingFound,
    /// The user wants the new version now, but the app may not quit yet. See
    /// [`Sparkle::hold_relaunch`].
    RelaunchHeld { version: String },
    /// A check is over, whatever came of it. The user may have changed the [`Switches`] in
    /// one of Sparkle's dialogs.
    CheckEnded,
}

/// What Sparkle does by itself. It remembers this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switches {
    pub checks: bool,
    pub downloads: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Sparkle has to be started on the main thread")]
    NotOnMainThread,
    #[error("this build has no Sparkle.framework")]
    Missing,
    #[error("Sparkle.framework can't be loaded")]
    NotLoadable,
}

/// The running updater. It stays on the main thread.
pub struct Sparkle {
    updater: Retained<AnyObject>,
    delegate: Retained<Delegate>,
    /// Owns the updater.
    _controller: Retained<AnyObject>,
}

impl Sparkle {
    /// Starts the updater, which then checks on its own schedule. Versions with one of the
    /// tags in `channels` are offered besides those without a tag.
    pub fn start(channels: &'static [&'static str]) -> Result<(Self, mpsc::UnboundedReceiver<Event>), Error> {
        let main_thread = MainThreadMarker::new().ok_or(Error::NotOnMainThread)?;
        let class = load()?;
        let (events, received) = mpsc::unbounded_channel();
        let delegate = Delegate::new(channels, events, main_thread);
        // SAFETY: these are the class, the selectors and the types of Sparkle 2's
        // `SPUStandardUpdaterController`, and this is the main thread. The delegates are weak
        // references there, and `Self` keeps the object alive.
        let (controller, updater) = unsafe {
            let allocated: Allocated<AnyObject> = msg_send![class, alloc];
            let controller: Retained<AnyObject> = msg_send![
                allocated,
                initWithStartingUpdater: true,
                updaterDelegate: &*delegate,
                userDriverDelegate: &*delegate,
            ];
            let updater: Retained<AnyObject> = msg_send![&controller, updater];
            (controller, updater)
        };
        Ok((Self { updater, delegate, _controller: controller }, received))
    }

    /// Checks because the user wants to know. Sparkle shows its own windows for that, also to
    /// install what it has found already.
    pub fn check(&self) {
        let updater = self.updater.clone();
        // SAFETY: `checkForUpdates` takes nothing and returns nothing.
        soon(move || unsafe { msg_send![&updater, checkForUpdates] });
    }

    /// Checks without showing anything. Sparkle doesn't allow that while automatic checks are
    /// off, so nothing happens then.
    pub fn check_quietly(&self) {
        if self.switches().checks {
            let updater = self.updater.clone();
            // SAFETY: `checkForUpdatesInBackground` takes nothing and returns nothing.
            soon(move || unsafe { msg_send![&updater, checkForUpdatesInBackground] });
        }
    }

    /// Applies from the next check on.
    pub fn set_channels(&self, channels: &'static [&'static str]) {
        self.delegate.set_channels(channels);
    }

    pub fn switches(&self) -> Switches {
        // SAFETY: both are `BOOL` properties.
        unsafe {
            Switches {
                checks: msg_send![&self.updater, automaticallyChecksForUpdates],
                downloads: msg_send![&self.updater, automaticallyDownloadsUpdates],
            }
        }
    }

    pub fn set_switches(&self, switches: Switches) {
        // SAFETY: both are `BOOL` properties.
        unsafe {
            let _: () = msg_send![&self.updater, setAutomaticallyChecksForUpdates: switches.checks];
            let _: () = msg_send![&self.updater, setAutomaticallyDownloadsUpdates: switches.downloads];
        }
    }

    /// While this is on, the app isn't relaunched for an update, even if the user asks for it.
    /// [`Event::RelaunchHeld`] tells when that happens.
    pub fn hold_relaunch(&self, hold: bool) {
        self.delegate.hold_relaunch(hold);
    }

    /// Relaunches into the new version, if that was held up before.
    pub fn relaunch(&self) {
        if let Some(relaunch) = self.delegate.take_relaunch() {
            soon(move || relaunch.call(()));
        }
    }
}

fn load() -> Result<&'static AnyClass, Error> {
    let frameworks = NSBundle::mainBundle().privateFrameworksPath().ok_or(Error::Missing)?;
    let path = NSString::from_str(&format!("{frameworks}/Sparkle.framework"));
    let framework = NSBundle::bundleWithPath(&path).ok_or(Error::Missing)?;
    // SAFETY: Sparkle has no initializers with conditions, and it is signed with the app.
    if !unsafe { framework.load() } {
        return Err(Error::NotLoadable);
    }
    AnyClass::get(c"SPUStandardUpdaterController").ok_or(Error::NotLoadable)
}

/// Runs `action` from the run loop. Sparkle opens windows and dialogs that wait for the user,
/// and neither may happen while the caller is in the middle of something.
fn soon(action: impl Fn() + 'static) {
    let block = RcBlock::new(action);
    // SAFETY: the block may only run on the main thread, and that is where the main run loop
    // runs it. It is called here on the main thread too, because `Sparkle` never leaves it.
    unsafe { NSRunLoop::mainRunLoop().performBlock(&block) };
}
