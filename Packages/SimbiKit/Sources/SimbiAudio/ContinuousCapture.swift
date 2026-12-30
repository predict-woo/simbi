import Foundation
import SimbiKit
import os

/// One audio source, used for one stretch of capture: a microphone or the
/// system-audio tap.
public protocol CaptureSource: Sendable {
    /// Starts capturing and returns 16 kHz mono batches. The stream ends
    /// after `stop()`, and also by itself when the device changed or went
    /// away: hardware formats are fixed at start, so carrying on takes a new
    /// source.
    func start() throws -> AsyncStream<[Float]>
    func stop()
}

/// Keeps capturing for as long as a recording runs. Sources end whenever
/// audio hardware changes (AirPods connecting, a dock being unplugged); this
/// opens the next one and continues in the same stream.
final class ContinuousCapture: Sendable {
    struct Timing: Sendable {
        /// Pause before opening the next source, for the devices to settle.
        var reopenDelay: Duration = .milliseconds(300)
        /// A source that delivers nothing for this long is replaced; nil for
        /// one that may legitimately be quiet.
        var stallTimeout: Duration?
    }

    private struct State {
        var source: (any CaptureSource)?
        var stopped = false
        var lastSign = ContinuousClock.now
        var interrupted = false
    }

    private let makeSource: @Sendable () throws -> any CaptureSource
    private let timing: Timing
    /// Called when the audio stops coming in, and when it is back.
    private let onInterruption: @Sendable (Bool) -> Void
    private let state = OSAllocatedUnfairLock(initialState: State())

    init(
        timing: Timing = Timing(), makeSource: @escaping @Sendable () throws -> any CaptureSource,
        onInterruption: @escaping @Sendable (Bool) -> Void = { _ in }
    ) {
        self.makeSource = makeSource
        self.timing = timing
        self.onInterruption = onInterruption
    }

    var isInterrupted: Bool { state.withLock { $0.interrupted } }

    /// Throws when the first source can't be opened; later ones are retried
    /// until `stop()`.
    func start() throws -> AsyncStream<[Float]> {
        let first = try open()
        let (stream, continuation) = AsyncStream.makeStream(of: [Float].self)
        let watchdog = Task { await watchForStalls() }
        Task {
            var batches: AsyncStream<[Float]>? = first
            while true {
                if let batches {
                    for await batch in batches {
                        report(interrupted: false)
                        continuation.yield(batch)
                    }
                }
                closeSource()
                guard !isStopped else { break }
                try? await Task.sleep(for: timing.reopenDelay)
                guard !isStopped else { break }
                do {
                    batches = try open()
                    Log.recording.info("capture continues with a new source")
                } catch {
                    batches = nil
                    if report(interrupted: true) {
                        Log.recording.warning("reopening a capture source failed: \(error)")
                    }
                }
            }
            watchdog.cancel()
            continuation.finish()
        }
        return stream
    }

    /// Ends the stream once everything captured so far is delivered.
    func stop() {
        state.withLock { $0.stopped = true }
        closeSource()
    }

    private var isStopped: Bool { state.withLock { $0.stopped } }

    private func open() throws -> AsyncStream<[Float]> {
        let source = try makeSource()
        let batches = try source.start()
        let stopped = state.withLock { state in
            state.lastSign = .now
            if !state.stopped { state.source = source }
            return state.stopped
        }
        if stopped { source.stop() }
        return batches
    }

    private func closeSource() {
        let source = state.withLock { state in
            defer { state.source = nil }
            return state.source
        }
        source?.stop()
    }

    /// Returns whether this is news.
    @discardableResult
    private func report(interrupted: Bool) -> Bool {
        let changed = state.withLock { state in
            if !interrupted { state.lastSign = .now }
            defer { state.interrupted = interrupted }
            return state.interrupted != interrupted
        }
        if changed { onInterruption(interrupted) }
        return changed
    }

    private func watchForStalls() async {
        guard let timeout = timing.stallTimeout else { return }
        while !Task.isCancelled {
            try? await Task.sleep(for: timeout / 4)
            let stalled = state.withLock { state in
                guard !state.stopped, ContinuousClock.now - state.lastSign > timeout else {
                    return false
                }
                state.lastSign = .now  // the next source gets its own chance
                return true
            }
            guard stalled else { continue }
            if report(interrupted: true) {
                Log.recording.warning("a capture source went silent; replacing it")
            }
            closeSource()
        }
    }
}
