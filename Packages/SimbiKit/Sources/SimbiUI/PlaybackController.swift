import Foundation
import Observation
import SimbiAudio
import SimbiKit

/// What `PlaybackController` needs from a player for one version of a file.
/// `AudioPlayback`, or a silent stand-in in tests.
protocol AudioPlaying: AnyObject, Sendable {
    var duration: TimeInterval { get }
    var position: TimeInterval { get }
    var isPlaying: Bool { get }
    var onEnded: (@Sendable () -> Void)? { get set }
    func play(from time: TimeInterval) throws
    func stop()
}

extension AudioPlayback: AudioPlaying {}

/// UI-facing playback state for one note's `audio.webm`
/// (player bar + click-to-seek playback in the transcript pane).
@MainActor
@Observable
final class PlaybackController {
    private(set) var isPlaying = false
    /// Timeline seconds — polled while playing, the resume point while
    /// paused.
    private(set) var position: TimeInterval = 0
    private(set) var duration: TimeInterval = 0
    /// False until the current version of the file has been read; the player
    /// bar shows a placeholder total until then.
    private(set) var durationKnown = false
    var hasAudio: Bool { fileStamp != nil }

    private let audioURL: URL
    private let openPlayer: @Sendable (URL) async -> (any AudioPlaying)?
    /// Belongs to one version of the file and never outlives it: audio can
    /// be created, replaced or removed outside Simbi.
    private var player: (any AudioPlaying)?
    private var fileStamp: FileStamp?
    private var loadTask: Task<Void, Never>?
    /// Where to start once the player is loaded.
    private var pendingStart: TimeInterval?
    /// True while the player bar is showing: a changed file is then read
    /// again right away.
    private var isShown = false
    private var tickTask: Task<Void, Never>?
    private var watcher: FileTreeWatcher?

    /// `openPlayer` is a test seam. Opening indexes the whole file, hundreds
    /// of milliseconds for a long recording, so it runs off the main thread.
    init(
        noteFolderURL: URL,
        openPlayer: @escaping @Sendable (URL) async -> (any AudioPlaying)? = { url in
            await Task.detached(priority: .userInitiated) {
                do {
                    return try AudioPlayback(fileURL: url)
                } catch {
                    Log.ui.error("opening audio.webm failed: \(error)")
                    return nil
                }
            }.value
        }
    ) {
        audioURL = NoteLayout.audioURL(noteFolder: noteFolderURL)
        self.openPlayer = openPlayer
        fileStamp = FileStamp.current(at: audioURL)
        watcher = FileTreeWatcher.observing(url: noteFolderURL) { [weak self] in
            self?.refreshFileState()
        }
    }

    // MARK: - The file

    /// The player bar appeared: reads the file, for its length and so that
    /// Play starts at once.
    func show() {
        isShown = true
        load()
    }

    /// The player bar went away, for example because a recording started: a
    /// growing file isn't worth reading on every change.
    func hide() {
        isShown = false
        loadTask?.cancel()
        loadTask = nil
    }

    private func load() {
        guard hasAudio, player == nil, loadTask == nil else { return }
        loadTask = Task { [weak self, audioURL, openPlayer] in
            let player = await openPlayer(audioURL)
            guard !Task.isCancelled else { return }
            self?.loaded(player)
        }
    }

    private func loaded(_ player: (any AudioPlaying)?) {
        loadTask = nil
        self.player = player
        duration = player?.duration ?? 0
        durationKnown = true
        player?.onEnded = { [weak self] in
            Task { @MainActor in self?.playbackEnded() }
        }
        if let start = pendingStart {
            pendingStart = nil
            play(from: start)
        }
    }

    func refreshFileState() {
        let latest = FileStamp.current(at: audioURL)
        guard latest != fileStamp else { return }
        stop()
        fileStamp = latest
        player = nil
        loadTask?.cancel()
        loadTask = nil
        position = 0
        duration = 0
        durationKnown = false
        if isShown { load() }
    }

    // MARK: - Transport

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
        guard let player else {
            pendingStart = time
            load()
            return
        }
        let start = time < player.duration ? max(0, time) : 0
        position = start
        do {
            try player.play(from: start)
            isPlaying = true
        } catch {
            Log.ui.error("playback failed: \(error)")
            isPlaying = false
        }
        tickTask?.cancel()
        tickTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(100))
                guard let self, self.isPlaying, let player = self.player else { break }
                self.position = player.position
            }
        }
    }

    /// Stops the audio but keeps `position` as the resume point.
    func pause() {
        if isPlaying, let player { position = player.position }
        stop()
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
        pendingStart = nil
        player?.stop()
        isPlaying = false
        tickTask?.cancel()
        tickTask = nil
    }

    /// The file ended, or the output device went away. By now the user may
    /// have started it again.
    private func playbackEnded() {
        guard let player, isPlaying, !player.isPlaying else { return }
        pause()
        if position >= duration { position = 0 }
    }
}
