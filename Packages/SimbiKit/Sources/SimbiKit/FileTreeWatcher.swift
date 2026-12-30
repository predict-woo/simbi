import CoreServices
import Foundation

/// Recursive FSEvents watcher over the Simbi home directory. Fires `onChange`
/// (coalesced by `latency`) on any file-system change below `url`, so external
/// edits — Finder, Codex threads, git — show up in the tree immediately.
/// Callbacks arrive on a private queue; hop to your own actor.
public final class FileTreeWatcher {
    private final class Callback {
        let onChange: @Sendable () -> Void
        init(_ onChange: @escaping @Sendable () -> Void) {
            self.onChange = onChange
        }
    }

    private let stream: FSEventStreamRef
    private let queue = DispatchQueue(label: "app.getsimbi.mac.file-tree-watcher")

    public init?(url: URL, latency: TimeInterval = 0.3, onChange: @escaping @Sendable () -> Void) {
        let callback = Callback(onChange)
        var context = FSEventStreamContext(
            version: 0,
            info: Unmanaged.passRetained(callback).toOpaque(),
            retain: nil,
            release: { info in
                guard let info else { return }
                Unmanaged<Callback>.fromOpaque(info).release()
            },
            copyDescription: nil
        )
        guard
            let stream = FSEventStreamCreate(
                kCFAllocatorDefault,
                { _, info, _, _, _, _ in
                    guard let info else { return }
                    Unmanaged<Callback>.fromOpaque(info).takeUnretainedValue().onChange()
                },
                &context,
                [url.path] as CFArray,
                FSEventStreamEventId(kFSEventStreamEventIdSinceNow),
                latency,
                FSEventStreamCreateFlags(kFSEventStreamCreateFlagNoDefer)
            )
        else {
            Unmanaged.passUnretained(callback).release()  // balance passRetained
            return nil
        }
        self.stream = stream
        FSEventStreamSetDispatchQueue(stream, queue)
        FSEventStreamStart(stream)
    }

    deinit {
        FSEventStreamStop(stream)
        FSEventStreamInvalidate(stream)
        FSEventStreamRelease(stream)  // context release callback frees Callback
    }

    /// Watches `url` and delivers each coalesced change to `handler` on the
    /// main actor — the stream-and-task plumbing every observing model used
    /// to repeat. Hold the returned watcher for the watch's lifetime:
    /// releasing it releases the internal stream's continuation, which
    /// finishes the stream and ends the delivery task, so a `[weak self]`
    /// handler leaks nothing.
    public static func observing(
        url: URL, latency: TimeInterval = 0.3,
        handler: @escaping @MainActor () -> Void
    ) -> FileTreeWatcher? {
        // One waiting event stands for any number of changes.
        let (events, continuation) = AsyncStream.makeStream(
            of: Void.self, bufferingPolicy: .bufferingNewest(1))
        guard
            let watcher = FileTreeWatcher(
                url: url, latency: latency,
                onChange: {
                    continuation.yield()
                })
        else { return nil }
        Task {
            for await _ in events {
                await handler()
            }
        }
        return watcher
    }
}
