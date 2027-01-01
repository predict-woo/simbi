use std::env;
use std::path::PathBuf;

/// The environment variables that change how a launch behaves, for development. They
/// are read once, at launch; an unset or unknown value means "off".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    /// `SIMBI_UI_PREVIEW=1`.
    pub preview: Option<Preview>,
    /// `SIMBI_NO_SPARKLE`, with any value: don't start the updater. When its check
    /// fails it shows an alert that blocks the whole app.
    pub no_sparkle: bool,
    /// `SIMBI_CAPTURE_FILE`: an audio file that recordings hear instead of the
    /// microphone and the system.
    pub capture_file: Option<PathBuf>,
    /// `SIMBI_MUTE`, with any value: recordings play without a sound.
    pub mute: bool,
}

/// Design review: rare states show without recording, playing or storing anything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    /// `SIMBI_UI_PREVIEW_WELCOME=1`: the welcome pane, even with notes, as long as
    /// none is open.
    pub welcome: bool,
    /// `SIMBI_UI_PREVIEW_SUMMARY=loading`: AI notes being written for the first time.
    pub summary_loading: bool,
    /// `SIMBI_UI_PREVIEW_ONBOARDING=1`: the first-run setup, with made-up
    /// permissions and downloads.
    pub onboarding: bool,
    /// `SIMBI_UI_PREVIEW_UPDATE=1.4.0`: this version was just found.
    pub update: Option<String>,
    /// `SIMBI_UI_PREVIEW_CODEX`: the state of the ChatGPT app, whatever it really is.
    pub codex: Option<CodexPreview>,
    /// `SIMBI_UI_PREVIEW_MEETING=us.zoom.xos`: the app with this bundle identifier seems to be in
    /// a meeting.
    pub meeting: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodexPreview {
    /// `notInstalled`
    NotInstalled,
    /// `signedOut`
    SignedOut,
    /// `connected`
    Connected,
}

impl Flags {
    pub fn from_env() -> Self {
        Self::read(|name| env::var(name).ok())
    }

    fn read(variable: impl Fn(&str) -> Option<String>) -> Self {
        let is = |name, value| variable(name).as_deref() == Some(value);
        let preview = is("SIMBI_UI_PREVIEW", "1").then(|| Preview {
            welcome: is("SIMBI_UI_PREVIEW_WELCOME", "1"),
            summary_loading: is("SIMBI_UI_PREVIEW_SUMMARY", "loading"),
            onboarding: is("SIMBI_UI_PREVIEW_ONBOARDING", "1"),
            update: variable("SIMBI_UI_PREVIEW_UPDATE"),
            codex: match variable("SIMBI_UI_PREVIEW_CODEX").as_deref() {
                Some("notInstalled") => Some(CodexPreview::NotInstalled),
                Some("signedOut") => Some(CodexPreview::SignedOut),
                Some("connected") => Some(CodexPreview::Connected),
                _ => None,
            },
            meeting: variable("SIMBI_UI_PREVIEW_MEETING"),
        });
        Self {
            preview,
            no_sparkle: variable("SIMBI_NO_SPARKLE").is_some(),
            capture_file: variable("SIMBI_CAPTURE_FILE").map(PathBuf::from),
            mute: variable("SIMBI_MUTE").is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(variables: &[(&str, &str)]) -> Flags {
        Flags::read(|name| variables.iter().find(|(key, _)| *key == name).map(|(_, value)| (*value).to_owned()))
    }

    #[test]
    fn everything_is_off_by_default() {
        assert_eq!(read(&[]), Flags::default());
        assert_eq!(read(&[("SIMBI_UI_PREVIEW", "yes")]), Flags::default());
    }

    #[test]
    fn previews_need_the_main_switch() {
        let details = [
            ("SIMBI_UI_PREVIEW_WELCOME", "1"),
            ("SIMBI_UI_PREVIEW_CODEX", "signedOut"),
            ("SIMBI_UI_PREVIEW_UPDATE", "1.4.0"),
            ("SIMBI_UI_PREVIEW_MEETING", "us.zoom.xos"),
        ];
        assert_eq!(read(&details).preview, None);

        let preview = read(&[&details[..], &[("SIMBI_UI_PREVIEW", "1")]].concat()).preview;
        let expected = Preview {
            welcome: true,
            codex: Some(CodexPreview::SignedOut),
            update: Some("1.4.0".into()),
            meeting: Some("us.zoom.xos".into()),
            ..Preview::default()
        };
        assert_eq!(preview, Some(expected));
    }

    #[test]
    fn a_file_can_stand_in_for_the_microphone() {
        assert_eq!(read(&[("SIMBI_CAPTURE_FILE", "/tmp/talk.wav")]).capture_file, Some("/tmp/talk.wav".into()));
    }

    #[test]
    fn any_value_turns_sparkle_and_the_sound_off() {
        assert!(read(&[("SIMBI_NO_SPARKLE", "")]).no_sparkle);
        assert!(read(&[("SIMBI_MUTE", "")]).mute);
    }
}
