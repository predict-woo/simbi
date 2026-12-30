import Foundation
import Testing

@testable import SimbiUI

@Suite("TitleController")
struct TitleControllerTests {
    @Test("auto-generation gating")
    func autoGate() {
        #expect(
            TitleController.shouldAutoGenerate(
                enabled: true, titleIsDefault: true, transcriptHasCues: true,
                codexAvailable: true,
                alreadyWorking: false, recordingActive: false))
        #expect(
            !TitleController.shouldAutoGenerate(
                enabled: false, titleIsDefault: true, transcriptHasCues: true,
                codexAvailable: true, alreadyWorking: false, recordingActive: false))
        // A renamed note is never touched — the whole point of the feature.
        #expect(
            !TitleController.shouldAutoGenerate(
                enabled: true, titleIsDefault: false, transcriptHasCues: true,
                codexAvailable: true,
                alreadyWorking: false, recordingActive: false))
        #expect(
            !TitleController.shouldAutoGenerate(
                enabled: true, titleIsDefault: true, transcriptHasCues: false,
                codexAvailable: true,
                alreadyWorking: false, recordingActive: false))
        #expect(
            !TitleController.shouldAutoGenerate(
                enabled: true, titleIsDefault: true, transcriptHasCues: true,
                codexAvailable: false,
                alreadyWorking: false, recordingActive: false))
        #expect(
            !TitleController.shouldAutoGenerate(
                enabled: true, titleIsDefault: true, transcriptHasCues: true,
                codexAvailable: true,
                alreadyWorking: true, recordingActive: false))
        #expect(
            !TitleController.shouldAutoGenerate(
                enabled: true, titleIsDefault: true, transcriptHasCues: true,
                codexAvailable: true,
                alreadyWorking: false, recordingActive: true))
    }

    private func makeNote() throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "simbi-title-\(UUID().uuidString)/New Note", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    @Test("a note that never goes quiet is not renamed")
    @MainActor
    func renameSkippedWhenNeverQuiet() async throws {
        let url = try makeNote()
        defer { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
        let controller = TitleController(
            noteFolderURL: url, noteIsQuiet: { false },
            quietWaitTimeout: .milliseconds(100), quietPollInterval: .milliseconds(10))
        var renamedTo: String?
        controller.renameNote = { renamedTo = $0 }

        await controller.awaitQuietThenApply("Design Sync")
        #expect(renamedTo == nil)
    }

    @Test("the rename lands once the note goes quiet mid-wait")
    @MainActor
    func renameAppliesWhenQuietArrives() async throws {
        let url = try makeNote()
        defer { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
        var polls = 0
        let controller = TitleController(
            noteFolderURL: url,
            noteIsQuiet: {
                polls += 1
                return polls >= 3
            },
            quietWaitTimeout: .seconds(30), quietPollInterval: .milliseconds(10))
        var renamedTo: String?
        controller.renameNote = { renamedTo = $0 }

        await controller.awaitQuietThenApply("Design Sync")
        #expect(renamedTo == "Design Sync")
        #expect(polls >= 3)
    }

    @Test("the rename waits for a pause in typing")
    @MainActor
    func renameWaitsForTyping() async throws {
        let url = try makeNote()
        defer { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
        let controller = TitleController(
            noteFolderURL: url, noteIsQuiet: { true },
            quietWaitTimeout: .seconds(30), quietPollInterval: .milliseconds(10))
        var polls = 0
        controller.noteIsBeingEdited = {
            polls += 1
            return polls < 3
        }
        controller.renameNote = { _ in #expect(polls == 3) }
        await controller.awaitQuietThenApply("Design Sync")
        #expect(polls == 3)
    }

    @Test("a note the user renamed while the titler ran keeps their name")
    @MainActor
    func userRenameWins() async throws {
        let url = try makeNote()
        defer { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
        var renamedTo: String?

        // Renamed in Simbi.
        let retired = TitleController(noteFolderURL: url, noteIsQuiet: { true })
        retired.renameNote = { renamedTo = $0 }
        retired.retire()
        await retired.awaitQuietThenApply("Design Sync")
        #expect(renamedTo == nil)

        // Renamed in Finder.
        let stale = TitleController(noteFolderURL: url, noteIsQuiet: { true })
        stale.renameNote = { renamedTo = $0 }
        try FileManager.default.moveItem(
            at: url, to: url.deletingLastPathComponent().appending(path: "My Meeting"))
        await stale.awaitQuietThenApply("Design Sync")
        #expect(renamedTo == nil)
    }
}
