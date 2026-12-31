import Foundation
import SimbiAudio
import SimbiKit
import Testing

@testable import SimbiUI

@Suite("PlaybackController live file")
struct PlaybackControllerTests {
    @Test("audio availability follows external creation and deletion")
    @MainActor
    func followsAudioFile() throws {
        let folder = FileManager.default.temporaryDirectory
            .appending(path: "simbi-playback-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let audio = NoteLayout.audioURL(noteFolder: folder)
        let controller = PlaybackController(noteFolderURL: folder)
        #expect(!controller.hasAudio)

        try Data().write(to: audio)
        controller.refreshFileState()
        #expect(controller.hasAudio)

        try FileManager.default.removeItem(at: audio)
        controller.refreshFileState()
        #expect(!controller.hasAudio)
    }

    /// Plays nothing; the test says what happens.
    private final class FakePlayer: AudioPlaying, @unchecked Sendable {
        let duration: TimeInterval
        var position: TimeInterval = 0
        var isPlaying = false
        var onEnded: (@Sendable () -> Void)?
        private(set) var starts: [TimeInterval] = []

        init(duration: TimeInterval) { self.duration = duration }

        func play(from time: TimeInterval) {
            starts.append(time)
            position = time
            isPlaying = true
        }

        func stop() { isPlaying = false }

        /// What `AudioPlayback` does at the end of the file, or when the
        /// output device goes away.
        func end(at time: TimeInterval) {
            position = time
            isPlaying = false
            onEnded?()
        }
    }

    /// Opens players when the test says so, in the order they were asked
    /// for, to prove the controller never waits for one inline.
    private final class PlayerGate: @unchecked Sendable {
        private let lock = NSLock()
        private var pending: [CheckedContinuation<(any AudioPlaying)?, Never>] = []

        var open: @Sendable (URL) async -> (any AudioPlaying)? {
            { [self] _ in
                await withCheckedContinuation { continuation in
                    lock.withLock { pending.append(continuation) }
                }
            }
        }

        var pendingCount: Int { lock.withLock { pending.count } }

        func release(_ player: FakePlayer) {
            let next = lock.withLock { pending.isEmpty ? nil : pending.removeFirst() }
            next?.resume(returning: player)
        }
    }

    @MainActor
    private final class Fixture {
        let folder: URL
        let gate = PlayerGate()
        let controller: PlaybackController
        var audio: URL { NoteLayout.audioURL(noteFolder: folder) }

        init() throws {
            folder = FileManager.default.temporaryDirectory
                .appending(path: "simbi-playback-\(UUID().uuidString)")
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try Data("x".utf8).write(to: NoteLayout.audioURL(noteFolder: folder))
            controller = PlaybackController(noteFolderURL: folder, openPlayer: gate.open)
        }

        func load(_ player: FakePlayer) async throws {
            controller.show()
            try await eventually { self.gate.pendingCount == 1 }
            gate.release(player)
            try await eventually { self.controller.durationKnown }
        }

        func tearDown() { try? FileManager.default.removeItem(at: folder) }
    }

    @Test("showing the player bar never waits for the file to be read")
    @MainActor
    func showReturnsAtOnce() async throws {
        let fixture = try Fixture()
        defer { fixture.tearDown() }
        fixture.controller.show()
        #expect(!fixture.controller.durationKnown)
        #expect(fixture.controller.duration == 0)

        try await eventually { fixture.gate.pendingCount == 1 }
        fixture.gate.release(FakePlayer(duration: 42))
        try await eventually { fixture.controller.durationKnown }
        #expect(fixture.controller.duration == 42)
    }

    @Test("a replaced file is read again and the old one's result is dropped")
    @MainActor
    func replacedFileIsReadAgain() async throws {
        let fixture = try Fixture()
        defer { fixture.tearDown() }
        fixture.controller.show()
        try await eventually { fixture.gate.pendingCount == 1 }

        // Recording stop / import: the file changes after the bar appeared.
        try Data("yy".utf8).write(to: fixture.audio)
        fixture.controller.refreshFileState()
        try await eventually { fixture.gate.pendingCount == 2 }
        fixture.gate.release(FakePlayer(duration: 42))
        fixture.gate.release(FakePlayer(duration: 7))
        try await eventually { fixture.controller.durationKnown }
        #expect(fixture.controller.duration == 7)
    }

    @Test("a hidden player bar stops reading the file as it changes")
    @MainActor
    func hiddenBarStopsReading() async throws {
        let fixture = try Fixture()
        defer { fixture.tearDown() }
        try await fixture.load(FakePlayer(duration: 5))

        // Recording hides the bar; the growing file must not be indexed
        // again on every watcher tick.
        fixture.controller.hide()
        try Data("yy".utf8).write(to: fixture.audio)
        fixture.controller.refreshFileState()
        try await Task.sleep(for: .milliseconds(50))
        #expect(fixture.gate.pendingCount == 0)
        #expect(!fixture.controller.durationKnown)
    }

    @Test("a cue clicked before the file is read plays as soon as it is")
    @MainActor
    func playWaitsForTheFile() async throws {
        let fixture = try Fixture()
        defer { fixture.tearDown() }
        fixture.controller.play(from: 12)
        try await eventually { fixture.gate.pendingCount == 1 }
        let player = FakePlayer(duration: 60)
        fixture.gate.release(player)
        try await eventually { fixture.controller.isPlaying }
        #expect(player.starts == [12])
        fixture.controller.stop()
    }

    @Test("playing and seeking use the one player instead of opening the file again")
    @MainActor
    func seeksReuseThePlayer() async throws {
        let fixture = try Fixture()
        defer { fixture.tearDown() }
        let player = FakePlayer(duration: 60)
        try await fixture.load(player)
        fixture.controller.play(from: 1)
        fixture.controller.seek(to: 20)
        fixture.controller.play(from: 30)
        #expect(player.starts == [1, 20, 30])
        #expect(fixture.gate.pendingCount == 0)
        fixture.controller.stop()
    }

    @Test("losing the output device pauses where it was; the end of the file rewinds")
    @MainActor
    func endedPlayback() async throws {
        let fixture = try Fixture()
        defer { fixture.tearDown() }
        let player = FakePlayer(duration: 60)
        try await fixture.load(player)

        fixture.controller.play(from: 10)
        player.end(at: 25)
        try await eventually { !fixture.controller.isPlaying }
        #expect(fixture.controller.position == 25)

        fixture.controller.togglePlayPause()
        #expect(player.starts == [10, 25])
        player.end(at: 60)
        try await eventually { !fixture.controller.isPlaying }
        #expect(fixture.controller.position == 0)
    }

    @Test("a restart isn't undone by the end of what played before it")
    @MainActor
    func restartSurvivesALateEnd() async throws {
        let fixture = try Fixture()
        defer { fixture.tearDown() }
        let player = FakePlayer(duration: 60)
        try await fixture.load(player)
        fixture.controller.play(from: 59)
        player.end(at: 60)
        fixture.controller.play(from: 5)
        try await Task.sleep(for: .milliseconds(30))
        #expect(fixture.controller.isPlaying)
        fixture.controller.stop()
    }

    @Test("the length is the WebM's")
    @MainActor
    func realDuration() async throws {
        let fixture = try Fixture()
        defer { fixture.tearDown() }
        try FileManager.default.removeItem(at: fixture.audio)
        let encoder = try OpusWebMEncoder(fileURL: fixture.audio, mode: .create)
        try encoder.append(
            samples: [Float](repeating: 0, count: Int(OpusWebMFormat.sampleRate) * 3))
        try encoder.finish()
        let controller = PlaybackController(noteFolderURL: fixture.folder)
        controller.show()
        try await eventually { controller.durationKnown }
        #expect(abs(controller.duration - 3.0) < 0.05)
    }
}
