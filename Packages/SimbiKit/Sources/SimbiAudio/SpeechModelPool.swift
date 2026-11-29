import FluidAudio
import Foundation
import Observation
import SimbiKit

/// Warm-up progress for the onboarding download step
/// (docs/superpowers/specs/2026-08-17-onboarding-wizard-design.md).
/// `SpeechModelPool.warmUp()` is the only writer; views observe. Late
/// progress callbacks after `ready` are dropped so a background diarizer
/// load can never resurrect the download UI.
@MainActor @Observable
public final class ModelWarmupState {
    public enum Phase: Equatable {
        case idle
        /// Fraction 0...1 across both loads (the diarizer dominates).
        case downloading(fraction: Double, detail: String)
        case ready
        case failed(message: String)
    }

    public private(set) var phase: Phase = .idle

    func begin() {
        phase = .downloading(fraction: 0, detail: "Preparing")
    }

    /// Progress only moves forward: a retried file restarts its byte count,
    /// and the bar must not jump back for it.
    func report(fraction: Double, detail: String) {
        guard case .downloading(let current, _) = phase else { return }
        phase = .downloading(fraction: max(current, fraction), detail: detail)
    }

    func finish() {
        phase = .ready
    }

    func fail(message: String) {
        phase = .failed(message: message)
    }
}

/// Why the speaker model isn't available, in words a person can act on.
/// `underlying` keeps the raw error for the log.
public enum SpeechModelError: Error, CustomStringConvertible, CustomDebugStringConvertible {
    /// Downloading the model failed: offline, a server error, a file that
    /// failed its checksum.
    case downloadFailed(underlying: any Error)
    /// The model is on disk but didn't load: the Neural Engine compile or
    /// the bundle check failed.
    case loadFailed(underlying: any Error)

    public var description: String {
        switch self {
        case .downloadFailed:
            "Couldn't download the speaker model. Check your connection, then try again."
        case .loadFailed:
            "Couldn't load the speaker model. Try again, or restart Simbi if it keeps failing."
        }
    }

    public var debugDescription: String {
        switch self {
        case .downloadFailed(let underlying): "speaker model download failed: \(underlying)"
        case .loadFailed(let underlying): "speaker model load failed: \(underlying)"
        }
    }
}

/// Process-wide pool of loaded speech models. `warmUp()` runs at app
/// launch so that `prepare()` at record time is a cache hit instead of a
/// model load — pressing Record must not wait on models (SPEC.md §6).
///
/// The Silero VAD manager is an actor whose streaming calls take explicit
/// state, so one shared instance serves every stream. A Nemotron diarizer
/// holds its streaming state and step buffers, so its checkout is
/// exclusive: a recording or import claims one and checks it back in when
/// done. The pool parks at most one idle diarizer; a second concurrent user
/// loads another (fast once the model is downloaded and compiled), and the
/// surplus is dropped on check-in.
public final class SpeechModelPool: @unchecked Sendable {
    public static let shared = SpeechModelPool()

    /// Share of the warm-up bar for the download; the Neural Engine compile
    /// (about a minute, once per macOS build) fills the rest.
    static let downloadShare = 0.6

    /// Warm-up progress detail while the Neural Engine compile runs. That
    /// stage reports no real progress (its bar is eased), so progress lines
    /// show no time estimate for it.
    public static let optimizingDetail = "optimizing for this Mac"

    private let lock = NSLock()
    /// The pool's one unclaimed diarizer: a load in flight, or a finished
    /// load (warmed up or checked back in). Claiming it clears the slot.
    private var diarizerLoad: Task<LoadedDiarizer, Error>?
    private var vadLoad: Task<VadManager, Error>?
    private let store: NemotronModelStore

    init(store: NemotronModelStore = .shared) {
        self.store = store
    }

    /// Warm-up progress for the onboarding download step; only `warmUp()`
    /// drives it.
    @MainActor public static let warmupState = ModelWarmupState()

    /// Starts both model loads unless already loading/loaded, publishing
    /// progress to `warmupState`. Failures (e.g. first launch offline) are
    /// not cached here — they surface and retry on the next `warmUp()` or
    /// `prepare()`.
    public func warmUp() {
        lock.lock()
        let diarizer = diarizerLoadLocked(reportingProgress: true)
        let vad = vadLoadLocked()
        lock.unlock()
        Task { @MainActor in
            SpeechModelPool.warmupState.begin()
            do {
                _ = try await diarizer.value
                _ = try await vad.value
                SpeechModelPool.warmupState.finish()
            } catch {
                // Clear the failed loads so a retry restarts them. A load a
                // checkout already claimed (or replaced) is left alone.
                lock.withLock {
                    if diarizerLoad == diarizer { diarizerLoad = nil }
                    if vadLoad == vad { vadLoad = nil }
                }
                Log.recording.error("speech model warm-up failed: \(String(reflecting: error))")
                let message =
                    if case .loadFailed = error as? SpeechModelError {
                        "Preparing the speech models failed. Retry, or restart Simbi if it keeps failing."
                    } else {
                        "Model download failed. Check your connection and retry."
                    }
                SpeechModelPool.warmupState.fail(message: message)
            }
        }
    }

    /// Exclusive checkout of a loaded diarizer: the parked one, the load in
    /// flight, or a fresh load. Return it with `checkIn(_:)`.
    func checkOutDiarizer() async throws -> LoadedDiarizer {
        let load = lock.withLock {
            let load = diarizerLoadLocked()
            diarizerLoad = nil
            return load
        }
        return try await load.value
    }

    /// Returns a checked-out diarizer, reset. Parked if the slot is free,
    /// otherwise dropped (freeing its model).
    func checkIn(_ loaded: LoadedDiarizer) {
        loaded.diarizer.reset()
        lock.withLock {
            guard diarizerLoad == nil else { return }
            diarizerLoad = Task { () throws -> LoadedDiarizer in loaded }
        }
    }

    /// Makes sure a diarizer is downloaded, compiled and parked, without
    /// claiming it. Imports call this up front so a missing model fails the
    /// import before any audio is touched.
    func preloadDiarizer() async throws {
        let load = lock.withLock { diarizerLoadLocked() }
        do {
            _ = try await load.value
        } catch {
            lock.withLock { if diarizerLoad == load { diarizerLoad = nil } }
            throw error
        }
    }

    /// The shared VAD manager. A failed load is dropped so the next call
    /// retries.
    func vadManager() async throws -> VadManager {
        let load: Task<VadManager, Error> = lock.withLock { vadLoadLocked() }
        do {
            return try await load.value
        } catch {
            lock.withLock { if vadLoad == load { vadLoad = nil } }
            throw error
        }
    }

    /// Progress is only attached for `warmUp()`: checkout and preload paths
    /// must never resurrect the onboarding download UI. (VAD is ~1 MB next
    /// to the diarizer's ~208 MB, so it gates readiness but reports nothing.)
    private func diarizerLoadLocked(reportingProgress: Bool = false) -> Task<LoadedDiarizer, Error> {
        if let diarizerLoad { return diarizerLoad }
        let store = self.store
        let report = reportingProgress ? Self.reportWarmup : nil
        var downloadProgress: NemotronModelStore.Progress?
        if let report {
            downloadProgress = { fraction, detail in report(fraction * SpeechModelPool.downloadShare, detail) }
        }
        let load = Task { [downloadProgress] in
            let bundleURL: URL
            do {
                bundleURL = try await store.ensureInstalled(progress: downloadProgress)
            } catch {
                throw SpeechModelError.downloadFailed(underlying: error)
            }
            guard let report else { return try await Self.loadDiarizer(bundleURL: bundleURL) }
            // No progress comes out of the Neural Engine compile; ease the
            // bar toward full so a minute-long first compile never looks
            // stuck. A cached compile finishes before the first tick.
            let ticker = Task {
                let start = ContinuousClock.now
                while !Task.isCancelled {
                    let elapsed = (ContinuousClock.now - start).components
                    let seconds = Double(elapsed.seconds) + Double(elapsed.attoseconds) / 1e18
                    let eased = 1 - exp(-seconds / 25)
                    let share = SpeechModelPool.downloadShare
                    report(share + (0.99 - share) * eased, SpeechModelPool.optimizingDetail)
                    try await Task.sleep(for: .milliseconds(500))
                }
            }
            defer { ticker.cancel() }
            return try await Self.loadDiarizer(bundleURL: bundleURL)
        }
        diarizerLoad = load
        return load
    }

    private static func loadDiarizer(bundleURL: URL) async throws -> LoadedDiarizer {
        do {
            return try await LoadedDiarizer.load(bundleURL: bundleURL)
        } catch {
            throw SpeechModelError.loadFailed(underlying: error)
        }
    }

    private static let reportWarmup: @Sendable (Double, String) -> Void = { fraction, detail in
        Task { @MainActor in
            SpeechModelPool.warmupState.report(fraction: fraction, detail: detail)
        }
    }

    private func vadLoadLocked() -> Task<VadManager, Error> {
        if let vadLoad { return vadLoad }
        let load = Task { try await VadManager() }
        vadLoad = load
        return load
    }
}
