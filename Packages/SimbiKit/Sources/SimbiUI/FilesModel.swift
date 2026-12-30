import CodexKit
import Foundation
import Observation
import SimbiKit

/// Owns file import + conversion for one note: copies
/// dropped/picked files into `files/`, dispatches one converter thread per
/// file, and exposes per-row status for the UI. Shared per note (like
/// RecordingController) so conversions survive view recreation.
@MainActor
@Observable
final class FilesModel {
    struct FileRevision: Hashable {
        let modifiedAt: Date?
        let size: Int?
        let fileIdentifier: Data?
    }

    struct Row: Identifiable, Equatable {
        enum Status {
            /// Not converted yet: ChatGPT is missing or signed out.
            case waiting
            case converting
            case done
            case failed
        }

        let name: String
        let status: Status
        let threadId: String?
        let fileRevision: FileRevision
        var id: String { name }
    }

    static let registry = PerNoteRegistry<FilesModel>()

    static func shared(noteFolderURL: URL) -> FilesModel {
        registry.value(for: noteFolderURL) { FilesModel(noteFolderURL: $0) }
    }

    private(set) var rows: [Row] = []
    private(set) var importError: String?

    private let noteFolderURL: URL
    private let converter: FileConverter
    private let isConnected: @MainActor () -> Bool
    private var activeJobs: Set<String> = []
    /// Files whose conversion thread is running a turn the app did not
    /// start (typed in a viewer terminal). Suppresses refresh()'s
    /// stale-record re-dispatch while the turn runs; empty after a
    /// relaunch, so crash recovery behaves exactly as before.
    private var externalTurns: Set<String> = []
    private var watcher: FileTreeWatcher?
    private var threadEvents: Task<Void, Never>?

    private var runningCopies = 0

    /// Files are being copied into the note right now.
    var isAddingFiles: Bool { runningCopies > 0 }

    /// Codex is writing into the note's `context/` right now.
    var isConverting: Bool { !activeJobs.isEmpty || !externalTurns.isEmpty }

    private var filesURL: URL { NoteLayout.filesDirURL(noteFolder: noteFolderURL) }

    func contextURL(for name: String) -> URL {
        NoteLayout.contextURL(noteFolder: noteFolderURL, fileName: name)
    }

    func fileURL(for name: String) -> URL {
        filesURL.appending(path: name)
    }

    /// All conversion-status writes funnel through here so a failed
    /// state.json save is logged instead of silently dropped.
    private nonisolated static func updateState(
        noteFolder: URL, _ mutate: (inout NoteRecordingState) -> Void
    ) {
        do {
            try NoteRecordingState.update(noteFolder: noteFolder, mutate)
        } catch {
            Log.files.error(
                "updating conversion state for \(noteFolder.lastPathComponent) failed: \(error)")
        }
    }

    init(
        noteFolderURL: URL, server: any CodexServer = CodexServices.appServer,
        isConnected: @escaping @MainActor () -> Bool = {
            CodexSetupModel.shared.state == .connected
        }
    ) {
        self.noteFolderURL = noteFolderURL
        self.isConnected = isConnected
        let choice = SimbiSettings.current()[.converter]
        self.converter = FileConverter(
            noteFolderURL: noteFolderURL, client: server,
            model: choice.model, effort: choice.effort,
            anydocPath: FileConverter.bundledAnydocPath,
            shouldArchiveOnJobEnd: { threadId in
                !(await ThreadViewerManager.shared.isOpen(threadId: threadId))
            },
            // Read INGEST.md per job so edits apply without a restart.
            instructionsTemplate: {
                AgentInstructions.ingest.contents(homeRootURL: SimbiHome().rootURL)
            })
        refresh()
        // Watch the note folder so external drops into files/ and converter
        // output in context/ show up live.
        watcher = FileTreeWatcher.observing(url: noteFolderURL) { [weak self] in
            self?.refresh()
        }
        threadEvents = Task { [weak self] in
            for await event in await server.events(of: ConversionThreadEvents.methods) {
                self?.handle(event)
            }
        }
    }

    /// The note folder is about to move: see `NoteControllers.retire`.
    func retire() {
        watcher = nil
        threadEvents?.cancel()
    }

    private func handle(_ event: CodexServerEvent) {
        switch event {
        case .notification(let method, let params):
            handleThreadEvent(method: method, params: params)
        case .connectionLost:
            guard !externalTurns.isEmpty else { return }
            externalTurns = []
            refresh()
        }
    }

    /// Status follows the thread. turn/started on a
    /// known converter thread shows converting; turn/completed re-verifies
    /// the output file — done when context/<name>.md is non-empty, failed
    /// otherwise. App-owned jobs (activeJobs) keep their own bookkeeping.
    private func handleThreadEvent(method: String, params: Data) {
        let state = NoteRecordingState.current(noteFolder: noteFolderURL)
        guard
            let effect = ConversionThreadEvents.effect(
                method: method, params: params,
                conversions: state.conversions, activeJobs: activeJobs)
        else { return }
        switch effect {
        case .turnBegan(let file):
            externalTurns.insert(file)
            Self.updateState(noteFolder: noteFolderURL) {
                $0.conversions[file]?.status = .converting
            }
        case .turnEnded(let file):
            externalTurns.remove(file)
            let done = WorkerOutput.exists(at: contextURL(for: file))
            Self.updateState(noteFolder: noteFolderURL) {
                $0.conversions[file]?.status = done ? .done : .failed
            }
        }
        refresh()
    }

    /// Copies files into `files/` under collision-free names; the originals
    /// are never modified. Conversion is dispatched by the refresh pass.
    func importFiles(_ urls: [URL]) {
        runningCopies += 1
        Task {
            defer { runningCopies -= 1 }
            do {
                try await Self.copy(urls, into: filesURL, noteFolder: noteFolderURL)
                importError = nil
            } catch {
                importError = error.localizedDescription
            }
            refresh()
        }
    }

    /// Off the main actor: a large file, or one on a slow disk, takes a
    /// while. Each copy arrives under a hidden name and is then renamed, so
    /// the watcher never sees (and converts) half a file.
    @concurrent private nonisolated static func copy(
        _ urls: [URL], into directory: URL, noteFolder: URL
    ) async throws {
        try NoteLayout.createDirectory(directory, inNote: noteFolder)
        for url in urls {
            let partial = directory.appending(path: ".\(UUID().uuidString)")
            do {
                try FileManager.default.copyItem(at: url, to: partial)
                let name = NoteOperations.availableFileName(url.lastPathComponent, in: directory)
                try FileManager.default.moveItem(at: partial, to: directory.appending(path: name))
            } catch {
                try? FileManager.default.removeItem(at: partial)
                throw error
            }
        }
    }

    /// Right-click → View Codex Thread: attach a viewer terminal to the
    /// file's conversion thread.
    func openThreadViewer(_ name: String) {
        let state = NoteRecordingState.current(noteFolder: noteFolderURL)
        guard let threadId = state.conversions[name]?.threadId else { return }
        ThreadViewerManager.shared.open(
            threadId: threadId, title: "Conversion: \(name)", noteFolderURL: noteFolderURL,
            archivesOnClose: true,
            isBusy: { [weak self] in
                guard let self else { return false }
                return self.activeJobs.contains(name) || self.externalTurns.contains(name)
            })
    }

    func retry(_ name: String) {
        Self.updateState(noteFolder: noteFolderURL) {
            $0.conversions[name] = nil
        }
        refresh()
    }

    /// Trashes the original and its converted markdown, and clears the
    /// conversion record so a re-added file with the same name converts
    /// fresh. Trash (not unlink) so a slip is recoverable, like Finder.
    func delete(_ name: String) {
        for url in [fileURL(for: name), contextURL(for: name)]
        where FileManager.default.fileExists(atPath: url.path) {
            do {
                try FileManager.default.trashItem(at: url, resultingItemURL: nil)
            } catch {
                Log.files.error("trashing \(url.lastPathComponent) failed: \(error)")
            }
        }
        Self.updateState(noteFolder: noteFolderURL) {
            $0.conversions[name] = nil
        }
        refresh()
    }

    /// Converts what was added while ChatGPT was missing or signed out.
    func convertWaiting() {
        guard isConnected(), rows.contains(where: { $0.status == .waiting }) else { return }
        refresh()
    }

    func refresh() {
        let names =
            ((try? FileManager.default.contentsOfDirectory(atPath: filesURL.path)) ?? [])
            .filter { !$0.hasPrefix(".") }
            .sorted()
        let state = NoteRecordingState.current(noteFolder: noteFolderURL)
        rows = names.map { name in
            Row(
                name: name, status: status(of: name, record: state.conversions[name]?.status),
                threadId: state.conversions[name]?.threadId,
                fileRevision: Self.fileRevision(at: fileURL(for: name)))
        }
    }

    /// Starts the conversion of a file that still needs one.
    private func status(
        of name: String, record: NoteRecordingState.FileConversion.Status?
    ) -> Row.Status {
        if activeJobs.contains(name) || externalTurns.contains(name) { return .converting }
        switch record {
        case .failed:
            return .failed
        case .done where FileManager.default.fileExists(atPath: contextURL(for: name).path):
            return .done
        default:
            // New file, a "converting" record from a run that died, or a
            // done record whose context file was deleted → (re)convert.
            guard isConnected() else { return .waiting }
            dispatch(name)
            return .converting
        }
    }

    private static func fileRevision(at url: URL) -> FileRevision {
        let values = try? url.resourceValues(
            forKeys: [
                .contentModificationDateKey, .fileSizeKey, .fileResourceIdentifierKey,
            ])
        return FileRevision(
            modifiedAt: values?.contentModificationDate,
            size: values?.fileSize,
            fileIdentifier: values?.fileResourceIdentifier as? Data)
    }

    private func dispatch(_ name: String) {
        activeJobs.insert(name)
        Self.updateState(noteFolder: noteFolderURL) {
            $0.conversions[name] = .init(status: .converting)
        }
        Task {
            let folder = noteFolderURL
            do {
                try await converter.convert(fileName: name) { threadId in
                    Self.updateState(noteFolder: folder) {
                        $0.conversions[name]?.threadId = threadId
                    }
                }
                Self.updateState(noteFolder: folder) {
                    $0.conversions[name] = .init(
                        status: .done, threadId: $0.conversions[name]?.threadId)
                }
            } catch {
                Log.files.error("converting \(name) failed: \(error)")
                Self.updateState(noteFolder: folder) {
                    $0.conversions[name] = .init(
                        status: .failed, threadId: $0.conversions[name]?.threadId)
                }
            }
            activeJobs.remove(name)
            refresh()
        }
    }
}
