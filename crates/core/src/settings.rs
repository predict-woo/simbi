use std::ops::{Index, IndexMut};

use serde::{Deserialize, Serialize};

use crate::{ColorTheme, FileError, Home, Instructions, json};

/// The app-wide settings, `.simbi/settings.json` in the notes folder. A missing key
/// means its default, so files from older versions keep working.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Stored", into = "Stored")]
pub struct Settings {
    pub color_theme: ColorTheme,
    pub transcript_fixer_enabled: bool,
    pub ai_notes_enabled: bool,
    pub note_title_enabled: bool,
    /// Whether editors mark words that may be misspelled.
    pub spell_check_enabled: bool,
    pub writing: WritingSettings,
    pub models: ModelChoices,
    /// What a recording listens to. At least one of the microphone and the system
    /// audio is on after loading.
    pub mic_enabled: bool,
    /// The input device to use; `None` follows the system's choice.
    pub mic_device_uid: Option<String>,
    pub system_audio_enabled: bool,
    /// Whether Simbi goes on in the menu bar after its last window.
    pub stays_in_menu_bar: bool,
    /// Whether to offer a note when an app seems to be in a meeting.
    pub meeting_alerts_enabled: bool,
    /// The bundle identifiers of the apps that aren't worth one.
    pub ignored_meeting_apps: Vec<String>,
}

/// How the text editors behave.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WritingSettings {
    pub grammar_check: bool,
    /// `# `, `- `, `**bold**` and the like take effect as they are typed.
    pub markdown_shortcuts: bool,
    /// An opening bracket or quotation mark brings its closing one.
    pub auto_pair: bool,
    /// Straight quotation marks and dashes become typographic ones.
    pub smart_punctuation: bool,
    /// `=` after a sum brings its answer.
    pub calculate: bool,
    /// A web address pasted over selected words makes them a link.
    pub paste_url_as_link: bool,
    /// The line being written stays in the middle.
    pub typewriter: bool,
    /// The paragraphs that aren't being written fade.
    pub paragraph_focus: bool,
    /// The caret glides to its next place.
    pub smooth_caret: bool,
    pub vim: bool,
    /// Pictures on the web are fetched and shown.
    pub remote_pictures: bool,
}

impl Default for WritingSettings {
    fn default() -> Self {
        Self {
            grammar_check: false,
            markdown_shortcuts: true,
            auto_pair: false,
            smart_punctuation: false,
            calculate: false,
            paste_url_as_link: false,
            typewriter: false,
            paragraph_focus: false,
            smooth_caret: false,
            vim: false,
            remote_pictures: true,
        }
    }
}

/// The Codex workers that can each have a model of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentRole {
    Fixer,
    Converter,
    Summary,
    Title,
}

/// Which model does a job, and how hard it thinks. `None` leaves it to Codex.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelChoice {
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// The model of every [`AgentRole`], which is also the index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelChoices {
    pub fixer: ModelChoice,
    pub converter: ModelChoice,
    pub summary: ModelChoice,
    pub title: ModelChoice,
}

impl AgentRole {
    /// In the order Settings lists them.
    pub const ALL: [Self; 4] = [Self::Fixer, Self::Converter, Self::Summary, Self::Title];

    pub fn instructions(self) -> Instructions {
        match self {
            Self::Fixer => Instructions::Fixer,
            Self::Converter => Instructions::Ingest,
            Self::Summary => Instructions::Summary,
            Self::Title => Instructions::Title,
        }
    }

    /// What Settings calls it.
    pub fn title(self) -> &'static str {
        self.instructions().title()
    }
}

impl Index<AgentRole> for ModelChoices {
    type Output = ModelChoice;

    fn index(&self, role: AgentRole) -> &ModelChoice {
        match role {
            AgentRole::Fixer => &self.fixer,
            AgentRole::Converter => &self.converter,
            AgentRole::Summary => &self.summary,
            AgentRole::Title => &self.title,
        }
    }
}

impl IndexMut<AgentRole> for ModelChoices {
    fn index_mut(&mut self, role: AgentRole) -> &mut ModelChoice {
        match role {
            AgentRole::Fixer => &mut self.fixer,
            AgentRole::Converter => &mut self.converter,
            AgentRole::Summary => &mut self.summary,
            AgentRole::Title => &mut self.title,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            color_theme: ColorTheme::default(),
            transcript_fixer_enabled: true,
            ai_notes_enabled: true,
            note_title_enabled: true,
            spell_check_enabled: false,
            writing: WritingSettings::default(),
            models: ModelChoices::default(),
            mic_enabled: true,
            mic_device_uid: None,
            system_audio_enabled: true,
            stays_in_menu_bar: true,
            meeting_alerts_enabled: true,
            ignored_meeting_apps: Vec::new(),
        }
    }
}

impl Settings {
    /// The stored settings, or `None` when this folder has none yet.
    pub fn load(home: &Home) -> Result<Option<Self>, FileError> {
        json::read(&home.settings_file())
    }

    /// The settings to go by right now: the defaults if the file is missing or
    /// can't be read.
    pub fn current(home: &Home) -> Self {
        Self::load(home).ok().flatten().unwrap_or_default()
    }

    pub fn save(&self, home: &Home) -> Result<(), FileError> {
        json::write(&home.settings_file(), self)
    }

    /// Changes the stored settings. Fails and leaves the file alone when it can't be
    /// read: a typo in a hand edit must not cost the user everything else in it.
    pub fn update(home: &Home, change: impl FnOnce(&mut Self)) -> Result<(), FileError> {
        let mut settings = Self::load(home)?.unwrap_or_default();
        change(&mut settings);
        settings.save(home)
    }
}

/// The file's own shape: one flat object.
#[derive(Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Stored {
    color_theme: ColorTheme,
    transcript_fixer_enabled: bool,
    ai_notes_enabled: bool,
    note_title_enabled: bool,
    spell_check_enabled: bool,
    writing: WritingSettings,
    fixer_model: Option<String>,
    fixer_effort: Option<String>,
    converter_model: Option<String>,
    converter_effort: Option<String>,
    summary_model: Option<String>,
    summary_effort: Option<String>,
    title_model: Option<String>,
    title_effort: Option<String>,
    mic_enabled: bool,
    #[serde(rename = "micDeviceUID")]
    mic_device_uid: Option<String>,
    system_audio_enabled: Option<bool>,
    stays_in_menu_bar: bool,
    meeting_alerts_enabled: bool,
    ignored_meeting_apps: Vec<String>,
    /// What older versions stored instead of the two switches: "mic" or
    /// "micAndSystem".
    #[serde(skip_serializing)]
    audio_source: Option<String>,
}

impl Default for Stored {
    fn default() -> Self {
        let mut stored = Self::from(Settings::default());
        // Unset, so that `audio_source` can decide.
        stored.system_audio_enabled = None;
        stored
    }
}

impl From<Settings> for Stored {
    fn from(settings: Settings) -> Self {
        let ModelChoices { fixer, converter, summary, title } = settings.models;
        Self {
            color_theme: settings.color_theme,
            transcript_fixer_enabled: settings.transcript_fixer_enabled,
            ai_notes_enabled: settings.ai_notes_enabled,
            note_title_enabled: settings.note_title_enabled,
            spell_check_enabled: settings.spell_check_enabled,
            writing: settings.writing,
            fixer_model: fixer.model,
            fixer_effort: fixer.effort,
            converter_model: converter.model,
            converter_effort: converter.effort,
            summary_model: summary.model,
            summary_effort: summary.effort,
            title_model: title.model,
            title_effort: title.effort,
            mic_enabled: settings.mic_enabled,
            mic_device_uid: settings.mic_device_uid,
            system_audio_enabled: Some(settings.system_audio_enabled),
            stays_in_menu_bar: settings.stays_in_menu_bar,
            meeting_alerts_enabled: settings.meeting_alerts_enabled,
            ignored_meeting_apps: settings.ignored_meeting_apps,
            audio_source: None,
        }
    }
}

impl From<Stored> for Settings {
    fn from(stored: Stored) -> Self {
        let system_audio_enabled =
            stored.system_audio_enabled.unwrap_or_else(|| stored.audio_source.as_deref() != Some("mic"));
        Self {
            color_theme: stored.color_theme,
            transcript_fixer_enabled: stored.transcript_fixer_enabled,
            ai_notes_enabled: stored.ai_notes_enabled,
            note_title_enabled: stored.note_title_enabled,
            spell_check_enabled: stored.spell_check_enabled,
            writing: stored.writing,
            models: ModelChoices {
                fixer: ModelChoice { model: stored.fixer_model, effort: stored.fixer_effort },
                converter: ModelChoice { model: stored.converter_model, effort: stored.converter_effort },
                summary: ModelChoice { model: stored.summary_model, effort: stored.summary_effort },
                title: ModelChoice { model: stored.title_model, effort: stored.title_effort },
            },
            mic_enabled: stored.mic_enabled || !system_audio_enabled,
            mic_device_uid: stored.mic_device_uid,
            system_audio_enabled,
            stays_in_menu_bar: stored.stays_in_menu_bar,
            meeting_alerts_enabled: stored.meeting_alerts_enabled,
            ignored_meeting_apps: stored.ignored_meeting_apps,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    fn temporary_home() -> (TempDir, Home) {
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(folder.path());
        home.bootstrap().unwrap();
        (folder, home)
    }

    fn choice(model: &str, effort: &str) -> ModelChoice {
        ModelChoice { model: Some(model.into()), effort: Some(effort.into()) }
    }

    fn parse(json: &str) -> Settings {
        json::from_slice(json.as_bytes()).unwrap()
    }

    #[test]
    fn settings_are_kept() {
        let (_folder, home) = temporary_home();
        let settings = Settings {
            models: ModelChoices {
                fixer: choice("gpt-5.4", "high"),
                converter: ModelChoice { model: None, effort: Some("low".into()) },
                summary: choice("gpt-5.4-mini", "medium"),
                title: choice("gpt-5.4-mini", "low"),
            },
            system_audio_enabled: false,
            mic_device_uid: Some("BuiltInMicrophoneDevice".into()),
            stays_in_menu_bar: false,
            meeting_alerts_enabled: false,
            ignored_meeting_apps: vec!["us.zoom.xos".into()],
            ..Settings::default()
        };
        settings.save(&home).unwrap();
        assert_eq!(Settings::load(&home).unwrap(), Some(settings));
    }

    #[test]
    fn reads_and_writes_the_format_of_existing_files() {
        // Written by the Swift app.
        let stored = r#"{
  "aiNotesEnabled" : true,
  "fixerEffort" : "high",
  "fixerModel" : "gpt-5.4",
  "micDeviceUID" : "UID",
  "micEnabled" : false,
  "noteTitleEnabled" : true,
  "systemAudioEnabled" : true,
  "transcriptFixerEnabled" : true
}"#;
        let settings = Settings {
            models: ModelChoices { fixer: choice("gpt-5.4", "high"), ..ModelChoices::default() },
            mic_enabled: false,
            mic_device_uid: Some("UID".into()),
            ..Settings::default()
        };
        assert_eq!(parse(stored), settings);
        let written = String::from_utf8(json::to_vec(&settings).unwrap()).unwrap();
        let (before_writing, _) = written.split_once(",\n  \"writing\": {").unwrap();
        let expected = stored
            .replace(" : ", ": ")
            .replace("  \"fixerEffort", "  \"colorTheme\": \"moss\",\n  \"fixerEffort")
            .replace("  \"micDevice", "  \"ignoredMeetingApps\": [],\n  \"meetingAlertsEnabled\": true,\n  \"micDevice")
            .replace(
                "  \"systemAudio",
                "  \"spellCheckEnabled\": false,\n  \"staysInMenuBar\": true,\n  \"systemAudio",
            );
        assert_eq!(format!("{before_writing}\n}}"), expected, "the same but for the spacing and what is new");
    }

    #[test]
    fn missing_and_unknown_keys_are_fine() {
        let vim = WritingSettings { vim: true, ..WritingSettings::default() };
        assert_eq!(parse(r#"{"writing": {"vim": true}}"#).writing, vim);
        assert_eq!(parse("{}"), Settings::default());
        assert_eq!(parse(r#"{"chatModel": "gpt-5", "micEnabled": null}"#), Settings::default());
    }

    #[test]
    fn every_color_theme_is_kept_and_an_unknown_one_is_the_default() {
        for color_theme in ColorTheme::ALL {
            let settings = Settings { color_theme, ..Settings::default() };
            assert_eq!(json::from_slice::<Settings>(&json::to_vec(&settings).unwrap()).unwrap(), settings);
        }
        assert_eq!(parse(r#"{"colorTheme": "ocean"}"#).color_theme, ColorTheme::Ocean);
        let from_a_later_version = parse(r#"{"colorTheme": "aurora", "micEnabled": false}"#);
        assert_eq!(from_a_later_version, Settings { mic_enabled: false, ..Settings::default() });
    }

    #[test]
    fn the_audio_source_of_older_files_becomes_two_switches() {
        let mic_only = parse(r#"{"audioSource":"mic"}"#);
        assert!(mic_only.mic_enabled && !mic_only.system_audio_enabled);
        let both = parse(r#"{"audioSource":"micAndSystem"}"#);
        assert!(both.mic_enabled && both.system_audio_enabled);
    }

    #[test]
    fn with_nothing_to_listen_to_the_microphone_comes_back_on() {
        assert!(parse(r#"{"micEnabled":false,"systemAudioEnabled":false}"#).mic_enabled);
    }

    #[test]
    fn an_update_keeps_the_rest_and_never_replaces_a_file_it_cannot_read() {
        let (_folder, home) = temporary_home();
        Settings::update(&home, |settings| settings.models.fixer.model = Some("gpt-5.4".into())).unwrap();
        Settings::update(&home, |settings| settings.mic_enabled = false).unwrap();
        let saved = Settings::load(&home).unwrap().unwrap();
        assert_eq!(saved.models.fixer.model.as_deref(), Some("gpt-5.4"));
        assert!(!saved.mic_enabled);

        let typo = r#"{"fixerModel": "gpt-5.4",}}"#;
        fs::write(home.settings_file(), typo).unwrap();
        let updated = Settings::update(&home, |settings| settings.mic_enabled = true);
        assert!(matches!(updated, Err(FileError::Invalid { .. })));
        assert_eq!(fs::read_to_string(home.settings_file()).unwrap(), typo);
        assert_eq!(Settings::current(&home), Settings::default());
    }

    #[test]
    fn every_role_has_a_choice_of_its_own() {
        let mut models = ModelChoices::default();
        for role in AgentRole::ALL {
            models[role].model = Some(format!("{role:?}"));
        }
        for role in AgentRole::ALL {
            assert_eq!(models[role].model, Some(format!("{role:?}")));
        }
    }
}
