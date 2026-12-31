//! What keeps the note from being recorded or transcribed the way it should be.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::{App, Entity};
use simbi_audio::SourceState;
use simbi_codex::SetupState;
use simbi_recording::transcription::Hold;

use crate::app::Simbi;
use crate::jobs::{NoteJobs, RecorderFailure, RecorderState};
use crate::ui::{Banner, SystemSettings};

pub fn banners(jobs: &Entity<NoteJobs>, cx: &App) -> Vec<Banner> {
    let jobs = jobs.read(cx);
    let recorder = jobs.recorder().read(cx);
    let recording = recorder.status();
    let microphone = recording.and_then(|status| status.microphone.as_ref());
    let system_audio = recording.and_then(|status| status.system_audio.as_ref());
    let failure = match recorder.state() {
        RecorderState::Failed(failure) => Some(failure),
        _ => None,
    };
    let import_failure = jobs.importer().read(cx).failure();
    let transcription = jobs.transcriber().read(cx).status();

    let banners = [
        setup_banner(cx).or_else(|| transcription.hold.and_then(hold_message).map(Banner::new)),
        failure.map(failure_banner),
        microphone.and_then(microphone_banner),
        system_audio.and_then(system_audio_banner),
        import_failure.map(Banner::new),
        transcription
            .interrupted_import
            .as_ref()
            .map(|file| Banner::new(format!("Importing {file} was interrupted. Import it again."))),
    ];
    banners.into_iter().flatten().collect()
}

/// Recording works without ChatGPT, but the words come from there.
fn setup_banner(cx: &App) -> Option<Banner> {
    let codex = Simbi::global(cx).codex.clone();
    let (message, label) = match codex.read(cx).setup() {
        SetupState::NotInstalled => {
            ("Simbi needs the ChatGPT app to transcribe. You can record without it.", "Get ChatGPT")
        }
        SetupState::SignedOut => {
            ("You aren't signed in to ChatGPT. Recordings are transcribed once you are.", "Open ChatGPT")
        }
        SetupState::Connected => return None,
    };
    let button = Button::new("set-up-codex").outline().label(label);
    Some(Banner::new(message).action(button.on_click(move |_, _, cx| codex.read(cx).continue_setup(cx))))
}

fn hold_message(hold: Hold) -> Option<&'static str> {
    Some(match hold {
        Hold::SignedOut => {
            "ChatGPT needs you to sign in again. Open the ChatGPT app, then transcription continues by itself."
        }
        Hold::Offline => {
            "ChatGPT can't be reached. The audio is saved, and transcription continues once you're back online."
        }
        Hold::ServerBusy => {
            "ChatGPT isn't taking requests right now. The audio is saved, and transcription continues by itself."
        }
        Hold::CannotSave => "The transcript can't be saved. Check that your disk has free space.",
    })
}

fn failure_banner(failure: &RecorderFailure) -> Banner {
    match failure {
        RecorderFailure::MicrophoneDenied => {
            Banner::new("Simbi may not use the microphone. Allow it in System Settings, then record again.")
                .icon(IconName::MicOff)
                .action(SystemSettings::Microphone.button().outline())
        }
        RecorderFailure::Other(message) => Banner::new(message.clone()),
    }
}

fn microphone_banner(state: &SourceState) -> Option<Banner> {
    let message = match state {
        SourceState::Live => return None,
        SourceState::StandIn => "Your microphone isn't connected. Simbi uses the system's default instead.",
        SourceState::Interrupted | SourceState::Unavailable(_) => {
            "The microphone stopped delivering sound. Simbi is reconnecting it."
        }
    };
    Some(Banner::new(message).icon(IconName::MicOff))
}

fn system_audio_banner(state: &SourceState) -> Option<Banner> {
    Some(
        match state {
            SourceState::Live | SourceState::StandIn => return None,
            SourceState::Interrupted => Banner::new("The Mac's own sound is interrupted. Simbi is reconnecting it."),
            SourceState::Unavailable(_) => {
                Banner::new("The Mac's own sound isn't being recorded. Allow it in System Settings.")
                    .action(SystemSettings::SystemAudio.button().outline())
            }
        }
        .icon(IconName::VolumeX),
    )
}
