import CodexKit
import Foundation
import Observation
import SimbiKit

/// Auto-titles one note: when a recording stops (transcript drained) and
/// the note still carries the default "New Note" name, a one-shot
/// NoteTitler thread proposes a title and the folder is renamed through
/// the sidebar's rename path. Failures are silent by design — the note
/// simply keeps its default name (degraded Codex is never a failure).
/// Shared per note like SummaryController so a run survives view
/// recreation.
@MainActor
@Observable
public final class TitleController {
    static let registry = PerNoteRegistry<TitleController>()

    static func shared(noteFolderURL: URL) -> TitleController {
        registry.value(for: noteFolderURL, make: { TitleController(noteFolderURL: $0) })
    }

    private(set) var working = false

    let noteFolderURL: URL
    private let titler: NoteTitler

    /// Renames the note folder — assigned by the note view, routed
    /// through FileTreeModel so sidebar order and selection follow. Nil once
    /// the note has been renamed or moved: the user's name wins.
    var renameNote: ((String) -> Void)?
    /// The rename opens the note anew at its new path, which would take the
    /// cursor away mid-sentence. Assigned with `renameNote`.
    var noteIsBeingEdited: () -> Bool = { false }

    /// Whether the note's other jobs are finished. The rename waits for
    /// that: it moves the folder, and the fixer, the uploads and the AI
    /// notes all hold its path.
    private let noteIsQuiet: @MainActor () -> Bool

    /// Generous bound on the quiet wait: the fixer reviews its remaining
    /// cues after recording stop and a long session takes minutes. On
    /// timeout the rename is skipped — the note keeps its default name
    /// and the next recording stop retries.
    private let quietWaitTimeout: Duration
    private let quietPollInterval: Duration

    /// The last three parameters are test seams.
    init(
        noteFolderURL: URL, noteIsQuiet: (@MainActor () -> Bool)? = nil,
        quietWaitTimeout: Duration = .seconds(300),
        quietPollInterval: Duration = .milliseconds(500)
    ) {
        self.noteFolderURL = noteFolderURL
        self.noteIsQuiet =
            noteIsQuiet ?? { NoteControllers.isQuiet(noteFolderURL: noteFolderURL) }
        self.quietWaitTimeout = quietWaitTimeout
        self.quietPollInterval = quietPollInterval
        let choice = SimbiSettings.current()[.title]
        self.titler = NoteTitler(
            noteFolderURL: noteFolderURL, client: CodexServices.appServer,
            model: choice.model, effort: choice.effort)
    }

    /// The note folder is about to move: a title still in the works must
    /// not rename whatever takes its place.
    func retire() {
        renameNote = nil
    }

    /// The shared live availability model — the same source the note
    /// view's degraded banner and the sidebar footer observe.
    var codexAvailable: Bool {
        CodexSetupModel.shared.state == .connected
    }

    /// A note the user (or a previous run) has renamed is never touched;
    /// otherwise the same gates as AI notes: cues exist, Codex works, no
    /// run in flight, no active recording.
    nonisolated static func shouldAutoGenerate(
        enabled: Bool, titleIsDefault: Bool, transcriptHasCues: Bool, codexAvailable: Bool,
        alreadyWorking: Bool, recordingActive: Bool
    ) -> Bool {
        enabled && titleIsDefault && transcriptHasCues && codexAvailable && !alreadyWorking
            && !recordingActive
    }

    /// The recording controller's clean-stop hook.
    func recordingDidStop() {
        guard
            Self.shouldAutoGenerate(
                enabled: SimbiSettings.current().noteTitleEnabled,
                titleIsDefault: NoteOperations.isDefaultNoteName(noteFolderURL.lastPathComponent),
                transcriptHasCues: VTT.transcriptHasCues(noteFolder: noteFolderURL),
                codexAvailable: codexAvailable,
                alreadyWorking: working,
                recordingActive: RecordingController.isCapturing(noteFolderURL: noteFolderURL))
        else { return }
        working = true
        Task {
            defer { working = false }
            do {
                let title = try await titler.generateTitle()
                await awaitQuietThenApply(title)
            } catch {
                Log.ui.error("titling failed for \(noteFolderURL.lastPathComponent): \(error)")
            }
        }
    }

    /// The title is generated eagerly (its thread only reads), but the
    /// rename waits until the note is quiet and nobody types in it. A restarted recording ends the
    /// wait: its own stop starts over with the fuller transcript.
    func awaitQuietThenApply(_ title: String) async {
        let deadline = ContinuousClock.now.advanced(by: quietWaitTimeout)
        while !noteIsQuiet() || noteIsBeingEdited() {
            guard !RecordingController.isCapturing(noteFolderURL: noteFolderURL) else { return }
            guard ContinuousClock.now < deadline else {
                Log.ui.info("note never went quiet, keeping default name")
                return
            }
            try? await Task.sleep(for: quietPollInterval)
        }
        // Gone when it was renamed outside Simbi meanwhile.
        guard FileManager.default.fileExists(atPath: noteFolderURL.path) else { return }
        // Collisions dedupe to "Title 2" style rather than failing.
        renameNote?(
            NoteOperations.availableName(title, in: noteFolderURL.deletingLastPathComponent()))
    }
}
