import AppKit
import Combine
import Observation
import SimbiKit

extension Notification.Name {
    /// Posted right before notes are renamed, moved or trashed.
    static let simbiWillMoveNotes = Notification.Name("app.getsimbi.mac.willMoveNotes")
}

/// Keeps one text editor synchronized with its file: clean external changes
/// reload immediately, edits autosave, and concurrent changes require an
/// explicit choice. Shared by every markdown editor in the app.
@MainActor
@Observable
final class AutosavingDocument {
    enum DiskSnapshot: Equatable, Sendable {
        case missing
        case contents(String)

        var text: String {
            switch self {
            case .missing: ""
            case .contents(let text): text
            }
        }
    }

    /// The file as read off the main thread when a note opens
    /// (`NoteOpenSnapshot`), plus the stamp it was read at.
    struct Preload: Equatable, Sendable {
        let contents: DiskSnapshot
        let stamp: FileStamp?

        /// Stamp first, then contents: a write racing the read leaves the
        /// stamp stale (forcing a re-read), never falsely fresh.
        nonisolated static func read(at url: URL) -> Preload {
            let stamp = FileStamp.current(at: url)
            return Preload(contents: readDiskSnapshot(at: url) ?? .missing, stamp: stamp)
        }
    }

    let fileURL: URL
    /// The editor's buffer; every edit schedules an autosave.
    var text: String {
        didSet { scheduleAutosave() }
    }
    var hasConflict: Bool { conflictingDiskSnapshot != nil }
    /// The last save didn't work (disk full, file locked or not readable).
    /// The next edit tries again.
    private(set) var saveFailed = false
    @ObservationIgnored private var lastEdit: ContinuousClock.Instant?

    @ObservationIgnored private var saveTask: Task<Void, Never>?
    private var watcher: FileTreeWatcher?
    private var saveObserver: AnyCancellable?
    /// The file as of the last watcher event: the folder's other files
    /// change all the time, and only this one is worth reading for.
    private var stamp: FileStamp?
    private var diskSnapshot: DiskSnapshot
    private var conflictingDiskSnapshot: DiskSnapshot?

    /// `initialText` overrides the plain file read — the instructions
    /// editor starts from the built-in default when its file is missing
    /// or blank.
    convenience init(fileURL: URL, initialText: String? = nil) {
        self.init(
            fileURL: fileURL, snapshot: Self.readDiskSnapshot(at: fileURL) ?? .missing,
            initialText: initialText)
    }

    /// Starts from contents read off the main thread at note open; if the
    /// file changed since (its stamp moved), reads the disk instead.
    convenience init(fileURL: URL, preloaded: Preload) {
        let snapshot =
            FileStamp.current(at: fileURL) == preloaded.stamp
            ? preloaded.contents
            : Self.readDiskSnapshot(at: fileURL) ?? .missing
        self.init(fileURL: fileURL, snapshot: snapshot, initialText: nil)
    }

    private init(fileURL: URL, snapshot: DiskSnapshot, initialText: String?) {
        self.fileURL = fileURL
        self.diskSnapshot = snapshot
        self.text = initialText ?? snapshot.text
        watcher = FileTreeWatcher.observing(url: fileURL.deletingLastPathComponent()) {
            [weak self] in
            self?.folderChanged()
        }
        // An edit made right before is still waiting for its save.
        let center = NotificationCenter.default
        saveObserver = center.publisher(for: NSApplication.willTerminateNotification)
            .merge(with: center.publisher(for: .simbiWillMoveNotes))
            .sink { [weak self] _ in MainActor.assumeIsolated { self?.saveNow() } }
    }

    /// Whether the user is typing, give or take a pause for thought.
    var isBeingEdited: Bool {
        lastEdit.map { ContinuousClock.now - $0 < .seconds(3) } ?? false
    }

    private func folderChanged() {
        let latest = FileStamp.current(at: fileURL)
        guard latest != stamp else { return }
        stamp = latest
        refreshFromDisk()
    }

    /// Debounced autosave; a pending save is superseded by the next edit.
    private func scheduleAutosave() {
        saveTask?.cancel()
        guard text != diskSnapshot.text, conflictingDiskSnapshot == nil else {
            saveTask = nil
            return
        }
        lastEdit = .now
        saveTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(500))
            guard !Task.isCancelled else { return }
            self?.saveNow()
        }
    }

    /// Never materializes a missing file for empty content: summary.md's
    /// mere existence is state (it makes the tab strip appear), so a note
    /// that never had AI notes must not gain an empty file.
    func saveNow() {
        saveTask?.cancel()
        saveTask = nil
        guard conflictingDiskSnapshot == nil, text != diskSnapshot.text else {
            saveFailed = false
            return
        }
        guard let currentDiskSnapshot = Self.readDiskSnapshot(at: fileURL) else {
            saveFailed = true
            return
        }
        guard currentDiskSnapshot == diskSnapshot else {
            if text == currentDiskSnapshot.text {
                diskSnapshot = currentDiskSnapshot
                return
            }
            conflictingDiskSnapshot = currentDiskSnapshot
            return
        }
        if text.isEmpty && currentDiskSnapshot == .missing { return }
        do {
            try text.write(to: fileURL, atomically: true, encoding: .utf8)
            diskSnapshot = .contents(text)
            saveFailed = false
        } catch {
            saveFailed = true
            Log.files.error("autosaving \(fileURL.lastPathComponent) failed: \(error)")
        }
    }

    /// Reconciles a watcher event. Content comparison filters both unrelated
    /// folder events and our own atomic saves; a dirty buffer is never replaced
    /// or written over a newer disk version without an explicit choice.
    func refreshFromDisk() {
        guard let latest = Self.readDiskSnapshot(at: fileURL), latest != diskSnapshot else {
            return
        }
        saveTask?.cancel()
        saveTask = nil
        if text == latest.text {
            diskSnapshot = latest
            conflictingDiskSnapshot = nil
            return
        }
        guard text == diskSnapshot.text else {
            conflictingDiskSnapshot = latest
            return
        }
        diskSnapshot = latest
        conflictingDiskSnapshot = nil
        text = latest.text
    }

    /// Explicit conflict resolution: discard the editor buffer and show the
    /// file's current contents.
    func reloadFromDisk() {
        guard let latest = Self.readDiskSnapshot(at: fileURL) else { return }
        saveTask?.cancel()
        saveTask = nil
        diskSnapshot = latest
        conflictingDiskSnapshot = nil
        text = latest.text
    }

    /// Explicit conflict resolution: keep the editor buffer and replace the
    /// newer disk contents. saveNow() performs one more comparison so another
    /// intervening external write produces a fresh conflict instead.
    func overwriteDisk() {
        guard conflictingDiskSnapshot != nil,
            let latest = Self.readDiskSnapshot(at: fileURL)
        else { return }
        diskSnapshot = latest
        conflictingDiskSnapshot = nil
        saveNow()
    }

    nonisolated private static func readDiskSnapshot(at url: URL) -> DiskSnapshot? {
        do {
            return .contents(try String(contentsOf: url, encoding: .utf8))
        } catch {
            // A file can disappear between an existence check and a read.
            guard FileManager.default.fileExists(atPath: url.path) else { return .missing }
            Log.files.error("reading \(url.lastPathComponent) after a file change failed: \(error)")
            return nil
        }
    }
}
