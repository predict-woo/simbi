import Foundation

/// Keeps a model in step with one file. The folder watcher fires for every
/// file in the note (several times a second while recording), so `refresh()`
/// reads only when this file really changed, and off the main thread.
@MainActor
final class FileFollower<Contents: Sendable> {
    private let url: URL
    private let read: @Sendable (URL) -> Contents
    private let apply: (Contents) -> Void
    private var stamp: FileStamp?
    private var reading = false

    /// `stamp` is that of the contents the model already has, if any.
    init(
        url: URL, stamp: FileStamp? = nil, read: @escaping @Sendable (URL) -> Contents,
        apply: @escaping (Contents) -> Void
    ) {
        self.url = url
        self.stamp = stamp
        self.read = read
        self.apply = apply
    }

    func refresh() {
        guard !reading else { return }
        // Stamp first, then contents: a write racing the read leaves the
        // stamp stale (forcing a re-read), never falsely fresh.
        let current = FileStamp.current(at: url)
        guard current != stamp else { return }
        stamp = current
        reading = true
        Task { [weak self, url, read] in
            let contents = await Task.detached(priority: .userInitiated) { read(url) }.value
            guard let self else { return }
            reading = false
            apply(contents)
            refresh()  // the file may have changed again meanwhile
        }
    }
}
