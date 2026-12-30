import Foundation
import SimbiKit
import Testing

@testable import SimbiUI

@Suite("SummaryController")
struct SummaryControllerTests {
    @Test("auto-generation gating")
    func autoGate() {
        #expect(
            SummaryController.shouldAutoGenerate(
                enabled: true, transcriptHasCues: true, codexAvailable: true,
                alreadyWorking: false,
                recordingActive: false))
        #expect(
            !SummaryController.shouldAutoGenerate(
                enabled: false, transcriptHasCues: true, codexAvailable: true,
                alreadyWorking: false, recordingActive: false))
        #expect(
            !SummaryController.shouldAutoGenerate(
                enabled: true, transcriptHasCues: false, codexAvailable: true,
                alreadyWorking: false,
                recordingActive: false))
        #expect(
            !SummaryController.shouldAutoGenerate(
                enabled: true, transcriptHasCues: true, codexAvailable: false,
                alreadyWorking: false,
                recordingActive: false))
        #expect(
            !SummaryController.shouldAutoGenerate(
                enabled: true, transcriptHasCues: true, codexAvailable: true,
                alreadyWorking: true,
                recordingActive: false))
        // No trigger while recording, ever.
        #expect(
            !SummaryController.shouldAutoGenerate(
                enabled: true, transcriptHasCues: true, codexAvailable: true,
                alreadyWorking: false,
                recordingActive: true))
    }

    @Test("first-generation placeholder outlives the mid-turn summary.md write")
    @MainActor
    func placeholderKeyedToRunNotFile() throws {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "simbi-sum-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: url) }
        let controller = SummaryController(noteFolderURL: url)

        controller.beginRun()
        #expect(controller.status == .working)
        #expect(controller.firstGenerationInFlight)

        // The summarizer thread writes summary.md mid-turn, seconds before
        // the turn completes. The placeholder must not drop on the file
        // appearing — only when the run finishes and the editor reloads.
        try "# notes".write(to: controller.summaryFileURL, atomically: true, encoding: .utf8)
        #expect(controller.firstGenerationInFlight)

        controller.finishRun()
        #expect(!controller.firstGenerationInFlight)
        #expect(controller.generationCount == 1)
        #expect(controller.status == .idle)
    }

    @Test("updating an existing summary is not a first generation")
    @MainActor
    func updateInPlaceSkipsPlaceholder() throws {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "simbi-sum-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: url) }
        let controller = SummaryController(noteFolderURL: url)
        try "# old notes".write(
            to: controller.summaryFileURL, atomically: true, encoding: .utf8)

        controller.beginRun()
        #expect(controller.status == .working)
        #expect(!controller.firstGenerationInFlight)
    }

    @Test("failed run drops the placeholder")
    @MainActor
    func failureDropsPlaceholder() throws {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "simbi-sum-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: url) }
        let controller = SummaryController(noteFolderURL: url)

        controller.beginRun()
        controller.finishRun(failedWith: "AI notes couldn't be updated.")
        #expect(!controller.firstGenerationInFlight)
        #expect(controller.generationCount == 0)
        #expect(controller.status == .failed("AI notes couldn't be updated."))
    }

    @Test("first-generation offer gating")
    func offerGate() {
        #expect(
            SummaryController.shouldOfferFirstGeneration(
                enabled: true, transcriptHasCues: true, summaryExists: false,
                statusIdle: true, recordingActive: false))
        #expect(
            !SummaryController.shouldOfferFirstGeneration(
                enabled: false, transcriptHasCues: true, summaryExists: false,
                statusIdle: true, recordingActive: false))
        #expect(
            !SummaryController.shouldOfferFirstGeneration(
                enabled: true, transcriptHasCues: false, summaryExists: false,
                statusIdle: true, recordingActive: false))
        #expect(
            !SummaryController.shouldOfferFirstGeneration(
                enabled: true, transcriptHasCues: true, summaryExists: true,
                statusIdle: true, recordingActive: false))
        // Working or failed states already show the tab strip; the offer
        // exists only for the strip-less idle state.
        #expect(
            !SummaryController.shouldOfferFirstGeneration(
                enabled: true, transcriptHasCues: true, summaryExists: false,
                statusIdle: false, recordingActive: false))
        // No trigger while recording, ever.
        #expect(
            !SummaryController.shouldOfferFirstGeneration(
                enabled: true, transcriptHasCues: true, summaryExists: false,
                statusIdle: true, recordingActive: true))
    }

    @Test("transcriptHasCues reads the transcript on init")
    @MainActor
    func transcriptHasCuesInitialRead() async throws {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "simbi-sum-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: url) }
        #expect(!SummaryController(noteFolderURL: url).transcriptHasCues)

        let vtt = """
            WEBVTT

            1
            00:00:00.000 --> 00:00:01.000
            <v Speaker 1>hello

            """
        try vtt.write(
            to: VTT.fileURL(noteFolder: url), atomically: true, encoding: .utf8)
        let controller = SummaryController(noteFolderURL: url)
        try await eventually { controller.transcriptHasCues }
    }

    @Test("external summary.md create and delete refresh existence")
    @MainActor
    func externalChangesRefreshExistence() throws {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "simbi-sum-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: url) }
        let summaryURL = NoteLayout.summaryURL(noteFolder: url)
        let controller = SummaryController(noteFolderURL: url)
        #expect(!controller.summaryExists)

        try "# notes".write(to: summaryURL, atomically: true, encoding: .utf8)
        controller.refreshFileState()
        #expect(controller.summaryExists)
        try FileManager.default.removeItem(at: summaryURL)
        controller.refreshFileState()
        #expect(!controller.summaryExists)
    }

    @Test("failed state clears on note close")
    @MainActor
    func failureClears() {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "simbi-sum-\(UUID().uuidString)")
        let controller = SummaryController(noteFolderURL: url)
        controller.markFailedForTesting("boom")
        #expect(controller.status == .failed("boom"))
        controller.clearFailureOnClose()
        #expect(controller.status == .idle)
        // A close during a run must not wipe the working state.
        controller.markWorkingForTesting()
        controller.clearFailureOnClose()
        #expect(controller.status == .working)
    }

    @MainActor
    private func makeController(summary: String) throws -> SummaryController {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "simbi-sum-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        try summary.write(
            to: NoteLayout.summaryURL(noteFolder: url), atomically: true, encoding: .utf8)
        return SummaryController(noteFolderURL: url)
    }

    @Test("a regeneration that fails brings the old summary back")
    @MainActor
    func failedRegenerationKeepsSummary() throws {
        let controller = try makeController(summary: "# old")
        defer { try? FileManager.default.removeItem(at: controller.noteFolderURL) }

        controller.setSummaryAside()
        controller.beginRun()
        #expect(controller.firstGenerationInFlight)
        // The thread may have written half of a new one.
        try "# ha".write(to: controller.summaryFileURL, atomically: true, encoding: .utf8)
        controller.finishRun(failedWith: "no")

        #expect(try String(contentsOf: controller.summaryFileURL, encoding: .utf8) == "# old")
        #expect(controller.summaryExists)
    }

    @Test("a regeneration that works replaces the old summary for good")
    @MainActor
    func regenerationReplacesSummary() throws {
        let controller = try makeController(summary: "# old")
        defer { try? FileManager.default.removeItem(at: controller.noteFolderURL) }

        controller.setSummaryAside()
        controller.beginRun()
        try "# new".write(to: controller.summaryFileURL, atomically: true, encoding: .utf8)
        controller.finishRun()

        let reopened = SummaryController(noteFolderURL: controller.noteFolderURL)
        #expect(try String(contentsOf: reopened.summaryFileURL, encoding: .utf8) == "# new")
    }

    @Test("quitting during a regeneration doesn't lose the old summary")
    @MainActor
    func quitDuringRegeneration() throws {
        let controller = try makeController(summary: "# old")
        defer { try? FileManager.default.removeItem(at: controller.noteFolderURL) }
        controller.setSummaryAside()
        controller.beginRun()

        let relaunched = SummaryController(noteFolderURL: controller.noteFolderURL)
        #expect(relaunched.summaryExists)
        #expect(try String(contentsOf: relaunched.summaryFileURL, encoding: .utf8) == "# old")
    }
}
