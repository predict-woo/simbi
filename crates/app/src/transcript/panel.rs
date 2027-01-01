//! The column next to the note: who said what, and the recording it comes from.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, FontWeight, IntoElement, ParentElement as _,
    PathPromptOptions, Render, SharedString, Styled as _, Subscription, Window, div, text,
};
use simbi_core::NoteFolder;
use simbi_core::transcript::speaker::RenameError;

use super::deck::Deck;
use super::list::{ListEvent, TranscriptList};
use super::player::Player;
use super::{Transcript, trouble, turn_to_recording};
use crate::app::Simbi;
use crate::jobs::NoteJobs;
use crate::ui::{Banner, icon_button};

pub struct TranscriptPanel {
    transcript: Entity<Transcript>,
    list: Entity<TranscriptList>,
    player: Entity<Player>,
    deck: Entity<Deck>,
    jobs: Entity<NoteJobs>,
    _subscriptions: Vec<Subscription>,
    /// Replaced together with the jobs.
    _jobs_subscriptions: Vec<Subscription>,
}

impl TranscriptPanel {
    pub fn new(
        note: &NoteFolder,
        transcript: Entity<Transcript>,
        jobs: Entity<NoteJobs>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Simbi { disk, codex, .. } = Simbi::global(cx).clone();
        let list = cx.new(|cx| TranscriptList::new(transcript.clone(), cx));
        let player = cx.new(|cx| Player::new(note.audio_file(), &disk, cx));
        let deck = cx.new(|cx| Deck::new(transcript.clone(), jobs.clone(), player.clone(), window, cx));
        let subscriptions = vec![
            cx.observe(&transcript, |_, _, cx| cx.notify()),
            cx.subscribe_in(&list, window, Self::list_event),
            cx.observe(&player, |this, _, cx| this.player_changed(cx)),
            cx.observe(&codex, |_, _, cx| cx.notify()),
        ];
        let jobs_subscriptions = Self::follow_jobs(&jobs, cx);
        let mut panel = Self {
            transcript,
            list,
            player,
            deck,
            jobs,
            _subscriptions: subscriptions,
            _jobs_subscriptions: jobs_subscriptions,
        };
        panel.jobs_changed(cx);
        panel
    }

    /// The note is at another path now, where other jobs work on it.
    pub fn moved(&mut self, note: &NoteFolder, jobs: Entity<NoteJobs>, cx: &mut Context<Self>) {
        self.player.update(cx, |player, _| player.moved(note.audio_file()));
        self.deck.update(cx, |deck, cx| deck.set_jobs(jobs.clone(), cx));
        self._jobs_subscriptions = Self::follow_jobs(&jobs, cx);
        self.jobs = jobs;
        self.jobs_changed(cx);
    }

    fn follow_jobs(jobs: &Entity<NoteJobs>, cx: &mut Context<Self>) -> Vec<Subscription> {
        let (recorder, importer, transcriber) = {
            let jobs = jobs.read(cx);
            (jobs.recorder().clone(), jobs.importer().clone(), jobs.transcriber().clone())
        };
        vec![
            cx.observe(jobs, |this, _, cx| this.jobs_changed(cx)),
            cx.observe(&recorder, |_, _, cx| cx.notify()),
            cx.observe(&importer, |_, _, cx| cx.notify()),
            cx.observe(&transcriber, |_, _, cx| cx.notify()),
        ]
    }

    fn jobs_changed(&mut self, cx: &mut Context<Self>) {
        let jobs = self.jobs.read(cx);
        let is_growing = jobs.recorder().read(cx).is_active() || jobs.importer().read(cx).is_writing_audio();
        self.player.update(cx, |player, cx| player.set_busy(is_growing, cx));
        cx.notify();
    }

    fn player_changed(&mut self, cx: &mut Context<Self>) {
        let player = self.player.read(cx);
        let (can_play, is_playing) = (player.is_available(), player.is_playing());
        let position = can_play.then(|| player.position());
        self.list.update(cx, |list, cx| {
            list.set_can_play(can_play, cx);
            list.set_position(position, is_playing, cx);
        });
        cx.notify();
    }

    /// Plays what was said at the cited `position`, and shows it. While the recording can't be
    /// heard, it is only shown.
    pub fn go_to(&mut self, position: Duration, cx: &mut Context<Self>) {
        let start = self.transcript.read(cx).content().start_cited_at(position);
        self.player.update(cx, |player, cx| {
            if player.is_available() && player.duration().is_none_or(|duration| start < duration) {
                player.play_from(start, cx);
            }
        });
        self.list.update(cx, |list, cx| list.reveal(position, cx));
    }

    /// What plays the recording, while there is one to hear.
    pub fn player(&self, cx: &App) -> Option<Entity<Player>> {
        Some(self.player.clone()).filter(|player| player.read(cx).is_available())
    }

    /// The moment a timestamp would stand for now: what is being recorded, or else where
    /// playback is. `None` without a recording.
    pub fn moment(&self, cx: &App) -> Option<Duration> {
        let recorder = self.jobs.read(cx).recorder().read(cx);
        let player = self.player.read(cx);
        let heard = || player.is_available().then(|| player.position());
        recorder.status().map(|status| status.elapsed).or_else(heard)
    }

    fn list_event(
        &mut self,
        _: &Entity<TranscriptList>,
        event: &ListEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ListEvent::Play(position) => {
                turn_to_recording(window, cx);
                self.player.update(cx, |player, cx| player.play_from(*position, cx));
            }
            ListEvent::RenameSpeaker { from, to } => {
                rename_speaker(&self.jobs, from.clone(), to.clone(), window, cx);
            }
        }
    }

    /// Asks for an audio or video file to make part of the note.
    fn choose_import(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
            extensions: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(files))) = chosen.await else { return };
            // The note may have been closed in the meantime.
            _ = this.update(cx, |this, cx| {
                let importer = this.jobs.read(cx).importer().clone();
                importer.update(cx, |importer, cx| files.iter().for_each(|file| importer.start(file, cx)));
            });
        })
        .detach();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let text = self.transcript.read(cx).content().as_text();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

/// Gives a speaker another name in the whole transcript, and says so if that doesn't work.
pub fn rename_speaker(
    jobs: &Entity<NoteJobs>,
    from: SharedString,
    to: SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let renaming = jobs.read(cx).transcriber().read(cx).rename_speaker(from, to);
    window
        .spawn(cx, async move |cx| {
            let Err(error) = renaming.await else { return };
            tracing::error!("renaming a speaker failed: {error}");
            // Nobody sees it any more when the window is closed.
            _ = cx.update(|window, cx| explain_kept_name(&error, window, cx));
        })
        .detach();
}

fn explain_kept_name(error: &RenameError, window: &mut Window, cx: &mut App) {
    let reason = match error {
        RenameError::InvalidName => "A name can't contain “>”.",
        RenameError::WouldInvalidate(_) => "The transcript can't be read right now.",
        RenameError::Io(_) => "The transcript can't be saved.",
    };
    window.open_alert_dialog(cx, move |alert, _, _| alert.title("The speaker keeps the old name").description(reason));
}

impl Render for TranscriptPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let transcript = self.transcript.read(cx);
        let has_lines = !transcript.content().lines().is_empty();
        let has_speech = transcript.content().has_speech();
        let damage = transcript.is_damaged().then(|| {
            Banner::new(if has_lines {
                "The transcript file can't be read right now. This is how it was before."
            } else {
                "The transcript file can't be read. Fix or remove transcript.vtt in the note's folder."
            })
        });
        let header = h_flex()
            .h_8()
            .px_3()
            .gap_1()
            .child(div().flex_1().text_sm().font_weight(FontWeight::SEMIBOLD).child(text!("Transcript")))
            .when(has_speech, |header| {
                header.child(
                    icon_button("copy-transcript", IconName::Copy, "Copy transcript")
                        .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                )
            });
        let silence = self.player.read(cx).failure().map(Banner::new);
        let banners = damage.into_iter().chain(silence).chain(trouble::banners(&self.jobs, cx));
        let can_import = !self.jobs.read(cx).is_listening(cx) && !self.player.read(cx).has_audio();
        let import = Button::new("import").ghost().small().label("Import audio or video…");
        let empty = v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .px_6()
            .gap_1()
            .text_sm()
            .text_center()
            .child(text!("Nothing recorded yet"))
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(text!("Record a conversation and Simbi writes down who said what.")),
            )
            .when(can_import, |empty| {
                empty.child(import.mt_2().on_click(cx.listener(|this, _, window, cx| this.choose_import(window, cx))))
            });
        v_flex()
            .size_full()
            .child(header)
            .children(banners.map(|banner| div().px_3().pb_2().child(banner)))
            .child(
                div().flex_1().min_h_0().map(
                    |body| {
                        if has_lines { body.child(self.list.clone()) } else { body.child(empty) }
                    },
                ),
            )
            .child(div().p_2().child(self.deck.clone()))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui_kit::{TestAppContext, px, size};
    use simbi_audio::webm::write_clip;

    use super::*;
    use crate::jobs::Recorder;
    use crate::testing::TestApp;
    use crate::transcript::TranscriptFile;

    const TRANSCRIPT: &str = "WEBVTT\n
1\n00:00:00.000 --> 00:00:01.500\n<v Dana>Shall we start?\n
2\n00:00:02.600 --> 00:00:04.000\n<v Mia>Yes.\n";

    fn open_panel(note: &NoteFolder, cx: &mut TestAppContext) -> Entity<TranscriptPanel> {
        let window = cx.open_window(size(px(360.), px(600.)), |window, cx| {
            let Simbi { disk, jobs, .. } = Simbi::global(cx).clone();
            let jobs = jobs.update(cx, |jobs, cx| jobs.of(note, cx));
            let transcript = cx.new(|cx| Transcript::new(note.clone(), TranscriptFile::read(note), &disk, cx));
            TranscriptPanel::new(note, transcript, jobs, window, cx)
        });
        window.root(cx).unwrap()
    }

    #[gpui_kit::test]
    fn a_timestamp_plays_from_the_line_it_cites(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        let note = app.add_note("Standup", cx);
        fs::write(note.transcript_file(), TRANSCRIPT).unwrap();
        write_clip(&note.audio_file(), &[0.; 5 * 16_000]).unwrap();
        let panel = open_panel(&note, cx);
        app.settle(cx);
        let player = panel.read_with(cx, |panel, _| panel.player.clone());
        let go_to = |seconds, cx: &mut TestAppContext| {
            panel.update(cx, |panel, cx| panel.go_to(Duration::from_secs(seconds), cx));
            player.read_with(cx, |player, _| {
                // A Mac without a sound output can only try.
                let has_started = player.is_playing() || player.failure().is_some();
                has_started.then(|| player.position().as_millis())
            })
        };

        assert_eq!(go_to(60, cx), None, "after the end there is nothing to hear");
        // The second line starts within second 2, which is what its timestamp is rounded down to.
        assert_eq!(go_to(2, cx), Some(2_600));
        assert_eq!(go_to(0, cx), Some(0), "while it plays already");
        assert_eq!(go_to(3, cx), Some(3_000), "in the middle of a line");

        // Someone writes the file.
        player.update(cx, |player, cx| player.set_busy(true, cx));
        assert_eq!(go_to(2, cx), None);
    }

    #[gpui_kit::test]
    fn a_moment_is_where_the_recording_is_or_where_it_was_paused(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        let note = app.add_note("Standup", cx);
        let panel = open_panel(&note, cx);
        let moment = |cx: &mut TestAppContext| panel.read_with(cx, |panel, cx| panel.moment(cx));
        assert_eq!(moment(cx), None, "nothing is recorded yet");

        let recorder = panel.read_with(cx, |panel, cx| panel.jobs.read(cx).recorder().clone());
        recorder.update(cx, Recorder::start);
        app.wait(Duration::from_secs(3), cx);
        let elapsed = recorder.read_with(cx, |recorder, _| recorder.status().map(|status| status.elapsed));
        assert!(elapsed > Some(Duration::from_secs(1)), "{elapsed:?}");
        assert_eq!(moment(cx), elapsed);

        recorder.update(cx, Recorder::stop);
        app.wait(Duration::from_secs(5), cx);
        let player = panel.read_with(cx, |panel, _| panel.player.clone());
        player.update(cx, |player, cx| player.seek(Duration::from_secs(1), cx));
        assert_eq!(moment(cx), Some(Duration::from_secs(1)));
    }
}
