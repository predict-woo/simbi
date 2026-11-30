import Foundation
import Observation
import SimbiAudio
import SimbiKit

/// UI-facing playback state for one note's `audio.webm` (SPEC.md §6:
/// player bar + click-to-seek playback in the transcript pane).
@MainActor
@Observable
final class PlaybackController {
    private struct AudioRevision: Equatable {
        let modifiedAt: Date?
        let size: UInt64?
        let fileIdentifier: UInt64?
    }

    private(set) var isPlaying = false
    /// Timeline seconds — polled while playing, the resume point while
    /// paused.
    private(set) var position: TimeInterval = 0
    /// Total timeline seconds; refreshed on play and `refreshDuration`
    /// (the file grows while recording).
    private(set) var duration: TimeInterval = 0
    /// False until `duration` has been measured for the current file
    /// revision; the player bar shows a placeholder total until then.
    private(set) var durationKnown = false
    private(set) var hasAudio: Bool

    private let audioURL: URL
    private let measureDuration: @Sendable (URL) async -> TimeInterval
    private var playback: AudioPlayback?
    private var tickTask: Task<Void, Never>?
    private var durationTask: Task<Void, Never>?
    /// True while the player bar is showing the duration: file changes
    /// (recording stop, import, external replace) then re-measure it.
    private var durationWanted = false
    private var audioRevision: AudioRevision?
    private var watcher: FileTreeWatcher?

    /// `measureDuration` is a test seam; production reads the WebM's
    /// cluster index off the main thread.
    init(
        noteFolderURL: URL,
        measureDuration: @escaping @Sendable (URL) async -> TimeInterval =
            PlaybackController.measureDurationOffMain
    ) {
        self.audioURL = NoteLayout.audioURL(noteFolder: noteFolderURL)
        self.measureDuration = measureDuration
        let revision = Self.revision(at: audioURL)
        self.audioRevision = revision
        self.hasAudio = revision != nil
        watcher = FileTreeWatcher.observing(url: noteFolderURL) { [weak self] in
            self?.refreshFileState()
        }
    }

    /// Measures the file's length without blocking the caller: indexing a
    /// long recording takes hundreds of milliseconds, which used to stall
    /// every note open. A result for a file revision that has since
    /// changed is dropped.
    func refreshDuration() {
        durationWanted = true
        durationTask?.cancel()
        let revision = audioRevision
        let url = audioURL
        let measure = measureDuration
        durationTask = Task { [weak self] in
            let measured = await measure(url)
            guard !Task.isCancelled, let self, self.audioRevision == revision else { return }
            self.duration = measured
            self.durationKnown = true
        }
    }

    /// The player bar went away (e.g. a recording started): stop keeping
    /// the duration current, so a growing file isn't re-indexed on every
    /// watcher tick. The next `refreshDuration()` resumes it.
    func stopRefreshingDuration() {
        durationWanted = false
        durationTask?.cancel()
        durationTask = nil
    }

    /// The WebM's timeline length, read off the main thread; 0 when the
    /// file can't be opened.
    nonisolated static func measureDurationOffMain(_ url: URL) async -> TimeInterval {
        await Task.detached(priority: .userInitiated) {
            guard let decoder = try? OpusWebMDecoder(fileURL: url) else { return 0 }
            return TimeInterval(decoder.endMilliseconds) / 1000
        }.value
    }

    /// Player-bar play/pause: resumes at the paused position, restarts
    /// from the top once the file has finished.
    func togglePlayPause() {
        if isPlaying {
            pause()
        } else {
            play(from: position)
        }
    }

    func play(from time: TimeInterval) {
        do {
            let playback = try ensurePlayback()
            duration = playback.duration
            durationKnown = true
            let start = min(max(0, time), duration)
            try playback.play(from: start >= duration ? 0 : start)
            isPlaying = true
            position = start >= duration ? 0 : start
            tickTask?.cancel()
            tickTask = Task { [weak self] in
                while !Task.isCancelled {
                    try? await Task.sleep(for: .milliseconds(100))
                    guard let self, self.isPlaying else { break }
                    self.position = self.playback?.position ?? 0
                }
            }
        } catch {
            Log.ui.error("playback failed: \(error)")
            isPlaying = false
        }
    }

    /// Stops the audio but keeps `position` as the resume point.
    func pause() {
        guard isPlaying, let playback else { return }
        position = playback.position
        playback.stop()
        isPlaying = false
        tickTask?.cancel()
        tickTask = nil
    }

    /// Scrubber seek: jumps there mid-play, or just moves the resume
    /// point while paused.
    func seek(to time: TimeInterval) {
        if isPlaying {
            play(from: time)
        } else {
            position = max(0, min(time, duration))
        }
    }

    func stop() {
        playback?.stop()
        isPlaying = false
        tickTask?.cancel()
        tickTask = nil
    }

    /// Audio can be created, replaced, or removed outside Simbi. A loaded
    /// decoder belongs to one exact file revision and must never outlive it.
    func refreshFileState() {
        let latest = Self.revision(at: audioURL)
        guard latest != audioRevision else { return }
        let hadPlayback = playback != nil
        stop()
        playback = nil
        durationTask?.cancel()
        durationTask = nil
        position = 0
        duration = 0
        durationKnown = false
        audioRevision = latest
        hasAudio = latest != nil
        // Opening a note no longer creates a player, so "a player existed"
        // alone would leave a showing bar's total blank after a recording
        // stops; a bar that is showing the duration re-measures too.
        if (hadPlayback || durationWanted) && hasAudio { refreshDuration() }
    }

    private func ensurePlayback() throws -> AudioPlayback {
        if let playback { return playback }
        let playback = try AudioPlayback(fileURL: audioURL)
        self.playback = playback
        playback.onFinished = { [weak self] in
            Task { @MainActor in self?.playbackFinished() }
        }
        return playback
    }

    private func playbackFinished() {
        isPlaying = false
        position = 0
        tickTask?.cancel()
        tickTask = nil
    }

    private static func revision(at url: URL) -> AudioRevision? {
        guard let values = try? FileManager.default.attributesOfItem(atPath: url.path) else {
            return nil
        }
        return AudioRevision(
            modifiedAt: values[.modificationDate] as? Date,
            size: (values[.size] as? NSNumber)?.uint64Value,
            fileIdentifier: (values[.systemFileNumber] as? NSNumber)?.uint64Value)
    }
}
