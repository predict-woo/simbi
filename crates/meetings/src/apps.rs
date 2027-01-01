//! What is known about apps that use the microphone.

use std::time::Duration;

/// An app that uses the microphone.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct App {
    /// Its bundle identifier, or the path of a program that is no app.
    pub id: String,
    /// What the user calls it.
    pub name: String,
}

/// Apps to talk to others with, and the names they are known by. Some have a helper that does the
/// talking.
const CALLS: &[(&str, &str)] = &[
    ("Cisco-Systems.Spark", "Webex"),
    ("com.apple.FaceTime", "FaceTime"),
    ("com.apple.mobilephone", "Phone"),
    ("com.cisco.webex", "Webex"),
    ("com.cisco.webexmeetingsapp", "Webex"),
    ("com.discordapp.Discord", "Discord"),
    ("com.facebook.archon", "Messenger"),
    ("com.hnc.Discord", "Discord"),
    ("com.kakao.KakaoTalkMac", "KakaoTalk"),
    ("com.microsoft.teams", "Microsoft Teams"),
    ("com.microsoft.teams2", "Microsoft Teams"),
    ("com.slack.Slack", "Slack"),
    ("com.tinyspeck.slackmacgap", "Slack"),
    ("jp.naver.line.mac", "LINE"),
    ("net.whatsapp.WhatsApp", "WhatsApp"),
    ("org.whispersystems.signal-desktop", "Signal"),
    ("ru.keepcoder.Telegram", "Telegram"),
    ("ru.keepcoder.TelegramLite", "Telegram"),
    ("us.zoom.xos", "Zoom"),
];

/// Google Meet and many others happen in one of these.
const BROWSERS: &[&str] = &[
    "ai.perplexity.comet",
    "app.zen-browser.zen",
    "at.studio.AsideBrowser",
    "com.apple.Safari",
    "com.apple.SafariTechnologyPreview",
    "com.brave.Browser",
    "com.brave.Browser.beta",
    "com.brave.Browser.nightly",
    "com.brave.Browser.origin",
    "com.browseros.BrowserOS",
    "com.duckduckgo.macos.browser",
    "com.google.Chrome",
    "com.google.Chrome.canary",
    "com.kagi.kagimacOS",
    "com.kagi.kagimacOS.RC",
    "com.microsoft.edgemac",
    "com.microsoft.edgemac.Beta",
    "com.microsoft.edgemac.Canary",
    "com.microsoft.edgemac.Dev",
    "com.operasoftware.Opera",
    "com.operasoftware.OperaDeveloper",
    "com.operasoftware.OperaGX",
    "com.operasoftware.OperaNext",
    "com.sigmaos.sigmaos.macos",
    "com.vivaldi.Vivaldi",
    "company.thebrowser.Browser",
    "company.thebrowser.dia",
    "net.imput.helium",
    "net.mullvad.mullvadbrowser",
    "net.waterfox.waterfox",
    "org.chromium.Chromium",
    "org.mozilla.firefox",
    "org.mozilla.firefoxdeveloperedition",
    "org.mozilla.librewolf",
    "org.mozilla.nightly",
    "org.torproject.torbrowser",
];

/// Dictation, recorders, editors and the like: they listen to one person.
const NO_MEETINGS: &[&str] = &[
    "/System/Library/PrivateFrameworks/AssistantServices.framework/Versions/A/Support/assistantd",
    "/System/Library/PrivateFrameworks/CoreSpeech.framework/corespeechd",
    "/System/Library/PrivateFrameworks/CoreSpeech.framework/corespeechd_system",
    "app.getsimbi.mac",
    "app.getsimbi.mac.debug",
    "com.TechSmith.Snagit",
    "com.TechSmith.Snagit2024",
    "com.anthropic.claude-code",
    "com.anthropic.claudefordesktop",
    "com.apple.QuickTimePlayerX",
    "com.apple.Siri",
    "com.apple.Sound-Settings.extension",
    "com.apple.VoiceMemos",
    "com.apple.campo",
    "com.apple.garageband10",
    "com.apple.inputmethod.ironwood",
    "com.apple.screenshot.launcher",
    "com.descript.beachcube",
    "com.electron.aqua-voice",
    "com.electron.wispr-flow",
    "com.exafunction.windsurf",
    "com.getcleanshot.app-setapp",
    "com.goodsnooze.macwhisper",
    "com.hyprnote.nightly",
    "com.hyprnote.stable",
    "com.loom.desktop",
    "com.microsoft.VSCode",
    "com.obsproject.obs-studio",
    "com.openai.chat",
    "com.openai.codex",
    "com.prakashjoshipax.VoiceInk",
    "com.raycast.macos",
    "com.seewillow.WillowMac",
    "com.superduper.superwhisper",
    "com.techsmith.camtasia",
    "com.techsmith.camtasia2024",
    "com.timpler.screenstudio",
    "com.todesktop.230313mzl4w4u92",
    "com.wulkano.kap",
    "com.wulkano.kap.helper",
    "dev.warp.Warp-Stable",
    "net.telestream.screenflow10",
    "pl.maketheweb.cleanshotx",
    "so.cap.desktop",
    "so.cap.desktop.dev",
];

impl App {
    /// An app goes by the name it is known by, whatever it calls itself.
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        let id = id.into();
        let known = CALLS.iter().find(|(known, _)| *known == id);
        let name = known.map_or_else(|| name.into(), |(_, name)| (*name).into());
        Self { id, name }
    }

    /// How long it has to use the microphone before it looks like a meeting. `None` if it never
    /// does.
    pub(crate) fn patience(&self) -> Option<Duration> {
        let id = self.id.as_str();
        if NO_MEETINGS.contains(&id) {
            return None;
        }
        let is_for_meetings = BROWSERS.contains(&id) || CALLS.iter().any(|(known, _)| *known == id);
        // Anything else may only be trying out the microphone.
        Some(Duration::from_secs(if is_for_meetings { 3 } else { 15 }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patience(id: &str) -> Option<u64> {
        App::new(id, "An app").patience().map(|patience| patience.as_secs())
    }

    #[test]
    fn known_apps_go_by_the_names_people_use() {
        assert_eq!(App::new("us.zoom.xos", "zoom.us").name, "Zoom");
        assert_eq!(App::new("com.example.calls", "Example Calls").name, "Example Calls");
    }

    #[test]
    fn what_people_meet_in_is_recognized_sooner() {
        assert_eq!(patience("us.zoom.xos"), Some(3));
        assert_eq!(patience("com.google.Chrome"), Some(3));
        assert_eq!(patience("com.example.calls"), Some(15));
    }

    #[test]
    fn dictation_and_recorders_are_no_meetings() {
        for id in ["com.apple.inputmethod.ironwood", "com.superduper.superwhisper", "app.getsimbi.mac"] {
            assert_eq!(patience(id), None, "{id}");
        }
    }
}
