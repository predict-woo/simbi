//! When Simbi may bother the user about a new version.
//!
//! The rules live here, apart from Sparkle, which does the updating.

use crate::Defaults;

/// How eagerly new versions are adopted. Sparkle stores this as two switches, and
/// they are the source of truth: its own dialogs change them too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateMode {
    /// Download in the background and install on quit.
    Automatic,
    /// Say that there is a new version and leave the rest to the user.
    #[default]
    NotifyOnly,
    /// Look for one only when the user asks.
    Never,
}

impl UpdateMode {
    pub const ALL: [Self; 3] = [Self::Automatic, Self::NotifyOnly, Self::Never];

    pub fn from_switches(checks_automatically: bool, downloads_automatically: bool) -> Self {
        match (checks_automatically, downloads_automatically) {
            // Without checks there is nothing to download, whatever the other says.
            (false, _) => Self::Never,
            (true, true) => Self::Automatic,
            (true, false) => Self::NotifyOnly,
        }
    }

    /// Sparkle's `automaticallyChecksForUpdates`.
    pub fn checks_automatically(self) -> bool {
        self != Self::Never
    }

    /// Sparkle's `automaticallyDownloadsUpdates`.
    pub fn downloads_automatically(self) -> bool {
        self == Self::Automatic
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Automatic => "Install automatically",
            Self::NotifyOnly => "Only notify me",
            Self::Never => "Never check",
        }
    }
}

/// Which versions the user gets. Both channels share one feed, where betas carry a
/// tag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateChannel {
    #[default]
    Stable,
    Beta,
}

impl UpdateChannel {
    pub const ALL: [Self; 2] = [Self::Stable, Self::Beta];

    const KEY: &str = "SimbiUpdateChannel";
    const BETA: &str = "beta";

    pub fn load(defaults: &Defaults) -> Self {
        if defaults.string(Self::KEY).as_deref() == Some(Self::BETA) { Self::Beta } else { Self::Stable }
    }

    pub fn save(self, defaults: &Defaults) {
        let name = match self {
            Self::Stable => "stable",
            Self::Beta => Self::BETA,
        };
        defaults.set_string(Self::KEY, name);
    }

    /// The tags Sparkle may offer besides untagged versions, which are for everyone.
    pub fn allowed_tags(self) -> &'static [&'static str] {
        match self {
            Self::Stable => &[],
            Self::Beta => &[Self::BETA],
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::Beta => "Beta",
        }
    }
}

/// What Sparkle has for us.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AvailableUpdate {
    #[default]
    None,
    /// Found but not downloaded.
    Found { version: String },
    /// Downloaded, waiting for a relaunch.
    Downloaded { version: String },
}

/// What the sidebar shows about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateNotice {
    Hidden,
    Available {
        version: String,
    },
    ReadyToInstall {
        version: String,
    },
    /// The user agreed to install it, which happens after the recording.
    WaitingForRecording {
        version: String,
    },
}

impl AvailableUpdate {
    /// What to show about this update.
    ///
    /// Losing a meeting to an updater is unforgivable, so nothing invites a restart
    /// during a recording. An update the user already agreed to does show then: that
    /// is reassurance, not a nag.
    pub fn notice(&self, mode: UpdateMode, is_recording: bool, relaunch_pending: bool) -> UpdateNotice {
        match self.clone() {
            Self::None => UpdateNotice::Hidden,
            Self::Found { version } | Self::Downloaded { version } if relaunch_pending => {
                UpdateNotice::WaitingForRecording { version }
            }
            _ if is_recording => UpdateNotice::Hidden,
            // The download is about to make it ready. A click now would be for nothing.
            Self::Found { .. } if mode.downloads_automatically() => UpdateNotice::Hidden,
            Self::Found { version } => UpdateNotice::Available { version },
            Self::Downloaded { version } => UpdateNotice::ReadyToInstall { version },
        }
    }
}

/// Whether an update may relaunch the app right now.
pub fn may_relaunch(is_recording: bool) -> bool {
    !is_recording
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TemporaryDefaults;

    const IDLE: bool = false;
    const RECORDING: bool = true;

    fn version() -> String {
        "1.3.0".into()
    }

    fn found() -> AvailableUpdate {
        AvailableUpdate::Found { version: version() }
    }

    fn downloaded() -> AvailableUpdate {
        AvailableUpdate::Downloaded { version: version() }
    }

    #[test]
    fn without_an_update_nothing_shows() {
        assert_eq!(AvailableUpdate::None.notice(UpdateMode::NotifyOnly, IDLE, false), UpdateNotice::Hidden);
    }

    #[test]
    fn a_found_update_shows_while_idle() {
        let notice = found().notice(UpdateMode::NotifyOnly, IDLE, false);
        assert_eq!(notice, UpdateNotice::Available { version: version() });
    }

    #[test]
    fn a_downloaded_update_shows_as_ready_while_idle() {
        let notice = downloaded().notice(UpdateMode::NotifyOnly, IDLE, false);
        assert_eq!(notice, UpdateNotice::ReadyToInstall { version: version() });
    }

    #[test]
    fn nothing_invites_a_restart_during_a_recording() {
        for update in [found(), downloaded(), AvailableUpdate::None] {
            assert_eq!(update.notice(UpdateMode::NotifyOnly, RECORDING, false), UpdateNotice::Hidden);
        }
    }

    #[test]
    fn an_install_the_user_agreed_to_shows_during_a_recording() {
        let notice = downloaded().notice(UpdateMode::NotifyOnly, RECORDING, true);
        assert_eq!(notice, UpdateNotice::WaitingForRecording { version: version() });
    }

    #[test]
    fn it_keeps_showing_as_waiting_until_the_relaunch() {
        // Between the end of the recording and the relaunch it must not turn back
        // into something to click.
        let notice = downloaded().notice(UpdateMode::NotifyOnly, IDLE, true);
        assert_eq!(notice, UpdateNotice::WaitingForRecording { version: version() });
    }

    #[test]
    fn a_pending_relaunch_without_an_update_shows_nothing() {
        assert_eq!(AvailableUpdate::None.notice(UpdateMode::NotifyOnly, IDLE, true), UpdateNotice::Hidden);
    }

    #[test]
    fn automatic_updates_are_not_announced_before_the_download() {
        assert_eq!(found().notice(UpdateMode::Automatic, IDLE, false), UpdateNotice::Hidden);
    }

    #[test]
    fn automatic_updates_show_once_they_are_ready() {
        let notice = downloaded().notice(UpdateMode::Automatic, IDLE, false);
        assert_eq!(notice, UpdateNotice::ReadyToInstall { version: version() });
    }

    #[test]
    fn a_recording_blocks_the_relaunch() {
        assert!(may_relaunch(IDLE));
        assert!(!may_relaunch(RECORDING));
    }

    #[test]
    fn a_new_install_is_only_notified() {
        assert_eq!(UpdateMode::default(), UpdateMode::NotifyOnly);
    }

    #[test]
    fn each_mode_stands_for_two_switches() {
        for (mode, checks, downloads) in [
            (UpdateMode::Automatic, true, true),
            (UpdateMode::NotifyOnly, true, false),
            (UpdateMode::Never, false, false),
        ] {
            assert_eq!((mode.checks_automatically(), mode.downloads_automatically()), (checks, downloads), "{mode:?}");
        }
    }

    #[test]
    fn a_mode_survives_the_trip_through_its_switches() {
        for mode in UpdateMode::ALL {
            let back = UpdateMode::from_switches(mode.checks_automatically(), mode.downloads_automatically());
            assert_eq!(back, mode);
        }
    }

    #[test]
    fn downloads_without_checks_mean_never() {
        assert_eq!(UpdateMode::from_switches(false, true), UpdateMode::Never);
    }

    #[test]
    fn the_stable_channel_allows_no_tags() {
        assert!(UpdateChannel::Stable.allowed_tags().is_empty());
    }

    #[test]
    fn the_beta_channel_allows_betas() {
        assert_eq!(UpdateChannel::Beta.allowed_tags(), ["beta"]);
    }

    #[test]
    fn the_channel_is_remembered_and_stable_at_first() {
        let defaults = TemporaryDefaults::new();
        assert_eq!(UpdateChannel::load(&defaults), UpdateChannel::Stable);
        for (channel, stored) in [(UpdateChannel::Beta, "beta"), (UpdateChannel::Stable, "stable")] {
            channel.save(&defaults);
            assert_eq!(defaults.string("SimbiUpdateChannel").as_deref(), Some(stored));
            assert_eq!(UpdateChannel::load(&defaults), channel);
        }
    }
}
