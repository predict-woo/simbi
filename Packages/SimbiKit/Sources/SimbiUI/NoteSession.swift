import Foundation
import Observation
import SimbiAudio
import SimbiKit

/// One open note: the models its panes show, and what happens between them.
/// The documents, the transcript and the player live as long as the session;
/// the controllers outlive it, so a recording goes on in a closed note.
@MainActor
@Observable
final class NoteSession {
    let noteFolderURL: URL
    let document: AutosavingDocument
    let aiDocument: AutosavingDocument
    let transcript: TranscriptModel
    let playback: PlaybackController
    let files: FilesModel
    let recorder: RecordingController
    let importer: ImportController
    let summary: SummaryController

    var selectedTab: EditorTab
    /// The cue a clicked citation points at.
    private(set) var citedCue: CueFlash?
    var speakerRenameFailed = false
    /// The cue list is built a run-loop turn after the rest of the note
    /// (see `NoteOpenCoordinator`).
    var transcriptListReady = false

    /// Renames the note folder. Goes through `FileTreeModel`, so the sidebar
    /// order and selection follow the folder to its new URL.
    let renameNote: (String) -> Void

    /// Starts every disk-backed model from `snapshot` (read off the main
    /// thread), so opening a note does no file I/O or VTT parsing here.
    init(
        noteFolderURL: URL, snapshot: NoteOpenSnapshot, renameNote: @escaping (String) -> Void
    ) {
        self.noteFolderURL = noteFolderURL
        self.renameNote = renameNote
        document = AutosavingDocument(
            fileURL: noteFolderURL.appending(path: FileTreeScanner.noteMarkerName),
            preloaded: snapshot.note)
        aiDocument = AutosavingDocument(
            fileURL: NoteLayout.summaryURL(noteFolder: noteFolderURL), preloaded: snapshot.summary)
        transcript = TranscriptModel(noteFolderURL: noteFolderURL, preloaded: snapshot.transcript)
        playback = PlaybackController(noteFolderURL: noteFolderURL)
        files = FilesModel.shared(noteFolderURL: noteFolderURL)
        recorder = RecordingController.shared(noteFolderURL: noteFolderURL)
        // Created on note open so a relaunch mid-import recovers (rollback
        // or background resume) without waiting for a files/ refresh.
        importer = ImportController.shared(noteFolderURL: noteFolderURL)
        summary = SummaryController.shared(noteFolderURL: noteFolderURL)
        // A note that already has AI notes opens on them, unless a recording
        // is underway.
        selectedTab =
            summary.summaryExists && !recorder.status.isCapturing ? .aiNotes : .myNotes
        connectControllers()
        recorder.resumePendingTranscription()
    }

    /// The controllers are shared per note and may still carry the hooks of
    /// an earlier session.
    private func connectControllers() {
        let titleController = TitleController.shared(noteFolderURL: noteFolderURL)
        titleController.renameNote = renameNote
        titleController.noteIsBeingEdited = { [weak document, weak aiDocument] in
            document?.isBeingEdited == true || aiDocument?.isBeingEdited == true
        }
        // A finished import is a finished recording as far as AI notes and
        // auto-titling are concerned. Both check their own settings.
        let recordingDidStop = { [weak summary, weak titleController] in
            summary?.recordingDidStop()
            titleController?.recordingDidStop()
        }
        recorder.onRecordingStopped = recordingDidStop
        importer.onImportFinished = recordingDidStop
        // Whatever starts a generation, it reads the note from disk.
        summary.flushEditorsBeforeGenerate = { [weak document, weak aiDocument] in
            document?.saveNow()
            aiDocument?.saveNow()
        }
    }

    /// The note is leaving the screen. Recording deliberately goes on (only
    /// the Stop button ends it); playback doesn't.
    func close() {
        document.saveNow()
        aiDocument.saveNow()
        summary.clearFailureOnClose()
        playback.stop()
    }

    /// Whether the note's audio can be played: not while capturing (the
    /// speakers would feed the mic) or while an import still writes it.
    var canPlay: Bool {
        !recorder.status.isCapturing && playback.hasAudio && !importer.decodingAudio
    }

    /// Upload is offered only for a note with no recording at all: the
    /// uploaded file becomes the note's recording, so once any audio exists
    /// the timeline belongs to Record.
    var canUploadAudio: Bool {
        !recorder.status.isCapturing && !recorder.hasRecording && !playback.hasAudio
            && !importer.isImporting
    }

    /// Starting a recording silences playback (speakers to mic feedback) and
    /// brings up My Notes, where live note-taking happens.
    func recorderStatusChanged() {
        if recorder.status.isCapturing { playback.pause() }
        if recorder.status == .recording { selectedTab = .myNotes }
    }

    /// Timestamp-shaped wiki links seek and flash; anything else is reserved
    /// for future note links and ignored.
    func followLink(_ target: String) {
        guard let seconds = TimestampLink.parse(target) else { return }
        if let row = transcript.content?.row(citedAt: seconds) {
            citedCue = CueFlash(row: row)
        }
        if canPlay {
            playback.play(from: seconds)
        }
    }

    /// Goes through whichever pipeline is writing the transcript, so the
    /// rename falls between two of its cues and loses neither.
    func renameSpeaker(from: String, to: String) {
        Task {
            do {
                if importer.isImporting {
                    try await importer.renameSpeaker(from: from, to: to)
                } else {
                    try await recorder.renameSpeaker(from: from, to: to)
                }
            } catch {
                Log.ui.error("renaming a speaker failed: \(error)")
                speakerRenameFailed = true
            }
        }
    }
}
