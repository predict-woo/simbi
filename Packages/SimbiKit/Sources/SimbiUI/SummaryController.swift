import CodexKit
import Foundation
import Observation
import SimbiKit

/// Owns AI-notes generation for one note: triggers the
/// NoteSummarizer and exposes tab-strip state. summary.md is written by
/// the summarizer thread directly (deliberate, for extensibility; user
/// decision 2026-08-10); AutosavingDocument watches and reloads it, while
/// generationCount forces an immediate completion refresh. Shared per note
/// like RecordingController so a generation survives view recreation.
@MainActor
@Observable
public final class SummaryController {
    public enum Status: Equatable {
        case idle
        case working
        case failed(String)
    }

    static let registry = PerNoteRegistry<SummaryController>()

    public static func shared(noteFolderURL: URL) -> SummaryController {
        registry.value(for: noteFolderURL, make: SummaryController.init(noteFolderURL:))
    }

    private(set) var status: Status = .idle
    /// Bumps after each successful generation; the note view reloads the
    /// AI Notes document (rewritten on disk by the summarizer thread)
    /// when it changes.
    private(set) var generationCount = 0
    /// True while a run that began with no summary.md on disk is in
    /// flight. This — not the watcher-backed summaryExists — is what keeps
    /// the first-generation placeholder up: the thread writes summary.md
    /// mid-turn, seconds before the turn completes and generationCount
    /// confirms the editor refresh, so a placeholder keyed to the file's
    /// existence dropped early and flashed an empty editor across that gap.
    private(set) var firstGenerationInFlight = false
    /// A recording stopped during a run: its cues need a run of their own.
    private var updateWhenDone = false

    let noteFolderURL: URL
    private let summarizer: NoteSummarizer

    init(noteFolderURL: URL) {
        self.noteFolderURL = noteFolderURL
        let choice = SimbiSettings.current()[.summary]
        self.summarizer = NoteSummarizer(
            noteFolderURL: noteFolderURL, client: CodexServices.appServer,
            model: choice.model, effort: choice.effort)
        self.summaryExists = FileManager.default.fileExists(
            atPath: NoteLayout.summaryURL(noteFolder: noteFolderURL).path)
        settlePreviousSummary()
        transcriptFollower = FileFollower(
            url: VTT.fileURL(noteFolder: noteFolderURL),
            read: { _ in VTT.transcriptHasCues(noteFolder: noteFolderURL) },
            apply: { [weak self] in self?.transcriptHasCues = $0 })
        watcher = FileTreeWatcher.observing(url: noteFolderURL) { [weak self] in
            self?.refreshFileState()
        }
        refreshFileState()
    }

    /// Internal (not private) so tests can drive the watcher path
    /// synchronously.
    func refreshFileState() {
        summaryExists = FileManager.default.fileExists(atPath: summaryFileURL.path)
        transcriptFollower?.refresh()
    }

    var summaryFileURL: URL { NoteLayout.summaryURL(noteFolder: noteFolderURL) }

    /// Flushes any pending debounced editor autosaves so the summarizer
    /// thread reads current note.md/summary.md from disk. Assigned by the
    /// note view, which owns the documents; nil when the note is closed —
    /// that path already flushed both documents in onDisappear.
    var flushEditorsBeforeGenerate: (() -> Void)?

    /// Whether summary.md is on disk — its mere existence makes the tab
    /// strip appear. Stored and watcher-refreshed so external creates and
    /// deletes (Finder, git, a chat thread) flip the strip live, not just
    /// in-app generations.
    private(set) var summaryExists: Bool

    /// Whether the transcript on disk has at least one cue — stored and
    /// watcher-refreshed like summaryExists, so late-draining uploads and
    /// external edits flip the first-generation offer live.
    private(set) var transcriptHasCues = false

    private var transcriptFollower: FileFollower<Bool>?
    private var watcher: FileTreeWatcher?

    /// The shared live availability model — the same source the note
    /// view's degraded banner and the sidebar footer observe.
    var codexAvailable: Bool {
        CodexSetupModel.shared.state == .connected
    }

    /// Degraded or empty recordings never auto-generate; a run
    /// already in flight is never doubled; an active recording never
    /// triggers (no trigger while recording).
    nonisolated static func shouldAutoGenerate(
        enabled: Bool, transcriptHasCues: Bool, codexAvailable: Bool, alreadyWorking: Bool,
        recordingActive: Bool
    ) -> Bool {
        enabled && transcriptHasCues && codexAvailable && !alreadyWorking && !recordingActive
    }

    /// Whether the note view offers a first-generation button (issue #3):
    /// the note has a transcript worth summarizing but no AI notes and no
    /// run in flight — the states where the tab strip (and so the
    /// regenerate button) doesn't exist yet. Codex availability is
    /// deliberately absent: like the regenerate button, the offer shows
    /// disabled with an explanatory tooltip when Codex is degraded.
    nonisolated static func shouldOfferFirstGeneration(
        enabled: @autoclosure () -> Bool, transcriptHasCues: Bool, summaryExists: Bool,
        statusIdle: Bool, recordingActive: Bool
    ) -> Bool {
        // `enabled` last: it reads settings.json, and the view asks often.
        transcriptHasCues && !summaryExists && statusIdle && !recordingActive && enabled()
    }

    /// The offer predicate over this note's live state.
    var canOfferFirstGeneration: Bool {
        Self.shouldOfferFirstGeneration(
            enabled: SimbiSettings.current().aiNotesEnabled,
            transcriptHasCues: transcriptHasCues, summaryExists: summaryExists,
            statusIdle: status == .idle,
            recordingActive: RecordingController.isCapturing(noteFolderURL: noteFolderURL))
    }

    /// The first-generation button, and the failed banner's Try Again. An
    /// existing summary.md is updated in place.
    func generate() {
        guard canGenerate else { return }
        run()
    }

    /// The tab strip's regenerate button: starts over (user decision
    /// 2026-08-10), discarding any hand edits. Only the recording-stop
    /// trigger and Try Again update in place.
    func regenerate() {
        guard canGenerate else { return }
        run(fresh: true)
    }

    /// The view gates its buttons too, but this holds regardless.
    private var canGenerate: Bool {
        status != .working && codexAvailable
            && !RecordingController.isCapturing(noteFolderURL: noteFolderURL)
            && SimbiSettings.current().aiNotesEnabled
    }

    /// The recording controller's clean-stop hook.
    func recordingDidStop() {
        if status == .working {
            updateWhenDone = true
            return
        }
        let hasCues = VTT.transcriptHasCues(noteFolder: noteFolderURL)
        guard
            Self.shouldAutoGenerate(
                enabled: SimbiSettings.current().aiNotesEnabled,
                transcriptHasCues: hasCues, codexAvailable: codexAvailable,
                alreadyWorking: status == .working,
                recordingActive: RecordingController.isCapturing(noteFolderURL: noteFolderURL))
        else { return }
        run()
    }

    /// A failed attempt keeps the strip (and its retry) alive only while
    /// the note stays open.
    func clearFailureOnClose() {
        if case .failed = status {
            status = .idle
        }
    }

    private func run(fresh: Bool = false) {
        // The open note's debounced autosaves must land on disk before
        // the turn starts: the thread reads note.md and summary.md there.
        flushEditorsBeforeGenerate?()
        if fresh { setSummaryAside() }
        beginRun()
        Task {
            do {
                try await summarizer.generate()
                finishRun()
            } catch {
                // The banner shows a fixed message; keep the real error
                // (including a thread-reported FAILED reason) in the log
                // for diagnosis.
                if case CodexWorkerError.reportedFailure(let reason) = error {
                    Log.ui.error(
                        "summarizer reported failure for \(noteFolderURL.lastPathComponent):"
                            + " \(reason)")
                } else {
                    Log.ui.error(
                        "summary generation failed for \(noteFolderURL.lastPathComponent):"
                            + " \(error)")
                }
                finishRun(failedWith: "AI notes couldn't be updated.")
            }
        }
    }

    /// Where a regeneration keeps the summary it replaces until the new one
    /// is written.
    private var previousSummaryURL: URL {
        NoteLayout.stateDirURL(noteFolder: noteFolderURL).appending(path: "previous-summary.md")
    }

    /// Moves summary.md out of the way so the thread writes from scratch.
    /// Internal so tests can bracket a run without a live app-server.
    func setSummaryAside() {
        guard FileManager.default.fileExists(atPath: summaryFileURL.path) else { return }
        do {
            try NoteLayout.createDirectory(
                previousSummaryURL.deletingLastPathComponent(), inNote: noteFolderURL)
            _ = try? FileManager.default.removeItem(at: previousSummaryURL)
            try FileManager.default.moveItem(at: summaryFileURL, to: previousSummaryURL)
        } catch {
            Log.ui.error("setting summary.md aside for a fresh generation failed: \(error)")
        }
    }

    /// Clears what `setSummaryAside` left: a new summary replaces it for
    /// good, and otherwise (the run failed, or the app quit during it) it
    /// comes back. `discardingNew` drops what a failed run may have written.
    private func settlePreviousSummary(discardingNew: Bool = false) {
        let fm = FileManager.default
        guard fm.fileExists(atPath: previousSummaryURL.path) else { return }
        do {
            if fm.fileExists(atPath: summaryFileURL.path), !discardingNew {
                try fm.removeItem(at: previousSummaryURL)
            } else {
                _ = try? fm.removeItem(at: summaryFileURL)
                try fm.moveItem(at: previousSummaryURL, to: summaryFileURL)
            }
        } catch {
            Log.ui.error("restoring the previous summary.md failed: \(error)")
        }
        summaryExists = fm.fileExists(atPath: summaryFileURL.path)
    }

    /// The synchronous state flips that bracket a run, split from
    /// run() so tests can drive a full run's transitions without a
    /// live app-server. First-ness is read from disk here, after any
    /// fresh-mode delete, so a regenerate counts as a first generation.
    func beginRun() {
        firstGenerationInFlight = !FileManager.default.fileExists(atPath: summaryFileURL.path)
        status = .working
    }

    func finishRun(failedWith message: String? = nil) {
        settlePreviousSummary(discardingNew: message != nil)
        firstGenerationInFlight = false
        if let message {
            status = .failed(message)
        } else {
            generationCount += 1
            status = .idle
        }
        if updateWhenDone {
            updateWhenDone = false
            recordingDidStop()
        }
    }

    // Test seams: status transitions without a live app-server.
    func markFailedForTesting(_ message: String) { status = .failed(message) }
    func markWorkingForTesting() { status = .working }
}
