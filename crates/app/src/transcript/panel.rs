//! The column next to the note: who said what, and the recording it comes from.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, ClipboardItem, Context, Entity, FontWeight, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div,
};
use simbi_core::NoteFolder;
use simbi_core::transcript::speaker::{self, RenameError};

use super::Transcript;
use super::list::{ListEvent, TranscriptList};
use crate::jobs::NoteJobs;
use crate::ui::{Banner, icon_button};

pub struct TranscriptPanel {
    note: NoteFolder,
    transcript: Entity<Transcript>,
    list: Entity<TranscriptList>,
    jobs: Entity<NoteJobs>,
    _subscriptions: [Subscription; 2],
}

impl TranscriptPanel {
    pub fn new(
        note: NoteFolder,
        transcript: Entity<Transcript>,
        jobs: Entity<NoteJobs>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let list = cx.new(|cx| TranscriptList::new(transcript.clone(), cx));
        let subscriptions =
            [cx.observe(&transcript, |_, _, cx| cx.notify()), cx.subscribe_in(&list, window, Self::list_event)];
        Self { note, transcript, list, jobs, _subscriptions: subscriptions }
    }

    /// The note is at another path now.
    pub fn moved(&mut self, note: NoteFolder, jobs: Entity<NoteJobs>, cx: &mut Context<Self>) {
        self.note = note;
        self.jobs = jobs;
        cx.notify();
    }

    /// Shows what was said at `position`.
    pub fn go_to(&mut self, position: Duration, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| list.reveal(position, cx));
    }

    fn list_event(
        &mut self,
        _: &Entity<TranscriptList>,
        event: &ListEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ListEvent::Play(_) => {}
            ListEvent::RenameSpeaker { from, to } => {
                let Err(error) = speaker::rename_in_note(&self.note, from, to) else { return };
                tracing::error!("renaming a speaker failed: {error}");
                let reason = match error {
                    RenameError::InvalidName => "A name can't contain “>”.",
                    RenameError::WouldInvalidate(_) => "The transcript can't be read right now.",
                    RenameError::Io(_) => "The transcript can't be saved.",
                };
                window.open_alert_dialog(cx, move |alert, _, _| {
                    alert.title("The speaker keeps the old name").description(reason)
                });
            }
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let text = self.transcript.read(cx).content().as_text();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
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
            .child(div().flex_1().text_sm().font_weight(FontWeight::SEMIBOLD).child("Transcript"))
            .when(has_speech, |header| {
                header.child(
                    icon_button("copy-transcript", IconName::Copy, "Copy transcript")
                        .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                )
            });
        let empty = v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .px_6()
            .gap_1()
            .text_sm()
            .text_center()
            .child("Nothing recorded yet")
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child("Record a conversation and Simbi writes down who said what."),
            );
        v_flex().size_full().child(header).children(damage.map(|banner| div().px_3().pb_2().child(banner))).child(
            div().flex_1().min_h_0().map(
                |body| {
                    if has_lines { body.child(self.list.clone()) } else { body.child(empty) }
                },
            ),
        )
    }
}
