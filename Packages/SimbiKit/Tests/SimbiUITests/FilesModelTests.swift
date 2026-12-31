import CodexKit
import Foundation
import SimbiKit
import Testing

@testable import SimbiUI

@Suite("FilesModel")
@MainActor
struct FilesModelTests {
    /// Refuses every request, so a conversion that starts fails at once.
    private struct RefusingServer: CodexServer {
        func request(method: String, params: [String: any Sendable]) async throws -> Data {
            throw CancellationError()
        }

        func events(of methods: Set<String>) async -> AsyncStream<CodexServerEvent> {
            AsyncStream { $0.finish() }
        }
    }

    private final class Connection {
        var isUp = false
    }

    @Test("a file added while ChatGPT is signed out waits, and converts once it is connected")
    func waitsForConnection() async throws {
        let note = FileManager.default.temporaryDirectory
            .appending(path: "files-model-\(UUID().uuidString)", directoryHint: .isDirectory)
        let files = NoteLayout.filesDirURL(noteFolder: note)
        try FileManager.default.createDirectory(at: files, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: note) }
        try Data("x".utf8).write(to: files.appending(path: "deck.pdf"))

        let connection = Connection()
        let model = FilesModel(
            noteFolderURL: note, server: RefusingServer(), isConnected: { connection.isUp })
        defer { model.retire() }
        #expect(model.rows.map(\.status) == [.waiting])
        #expect(NoteRecordingState.current(noteFolder: note).conversions.isEmpty)

        model.convertWaiting()
        #expect(model.rows.map(\.status) == [.waiting])

        connection.isUp = true
        model.convertWaiting()
        #expect(model.rows.map(\.status) == [.converting])
        try await eventually { model.rows.map(\.status) == [.failed] }
    }

    @Test("a note stays where it is while files are being copied into it")
    func copyingKeepsNoteInPlace() async throws {
        let home = FileManager.default.temporaryDirectory
            .appending(path: "files-model-\(UUID().uuidString)", directoryHint: .isDirectory)
        defer { try? FileManager.default.removeItem(at: home) }
        let note = home.appending(path: "Note", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: note, withIntermediateDirectories: true)
        let original = home.appending(path: "deck.pdf")
        try Data("x".utf8).write(to: original)
        let model = FilesModel.registry.value(for: note) {
            FilesModel(noteFolderURL: $0, server: RefusingServer(), isConnected: { false })
        }
        defer { NoteControllers.retire(in: note) }

        model.importFiles([original])
        #expect(NoteControllers.busyReason(in: note) != nil)
        try await eventually { NoteControllers.busyReason(in: note) == nil }
        #expect(model.rows.map(\.name) == ["deck.pdf"])
    }
}
