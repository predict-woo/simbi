import Foundation
import Testing

@testable import SimbiKit

@Suite("SimbiHome")
struct SimbiHomeTests {
    private func makeTempHome() throws -> SimbiHome {
        let root = FileManager.default.temporaryDirectory
            .appending(path: "simbi-home-\(UUID().uuidString)", directoryHint: .isDirectory)
        return SimbiHome(rootURL: root)
    }

    @Test("bootstrap creates root, instruction files, and default settings")
    func bootstrapCreatesWorld() throws {
        let home = try makeTempHome()
        defer { try? FileManager.default.removeItem(at: home.rootURL) }

        try home.bootstrap()

        #expect(FileManager.default.fileExists(atPath: home.rootURL.path))
        for file in AgentInstructions.allCases {
            let url = file.url(homeRootURL: home.rootURL)
            #expect(try String(contentsOf: url, encoding: .utf8) == file.defaultContents)
        }
        let settings = try SimbiSettings.load(from: home.settingsFileURL)
        #expect(settings == .default)
    }

    @Test("bootstrap never overwrites user-edited files")
    func bootstrapIsIdempotent() throws {
        let home = try makeTempHome()
        defer { try? FileManager.default.removeItem(at: home.rootURL) }

        try home.bootstrap()
        let agentsFileURL = AgentInstructions.agents.url(homeRootURL: home.rootURL)
        try "user edits".write(to: agentsFileURL, atomically: true, encoding: .utf8)
        var settings = SimbiSettings.default
        settings.transcriptFixerEnabled = false
        settings.aiNotesEnabled = false
        settings.noteTitleEnabled = false
        settings.fixerModel = "gpt-5.4"
        try settings.save(to: home.settingsFileURL)

        try home.bootstrap()

        #expect(try String(contentsOf: agentsFileURL, encoding: .utf8) == "user edits")
        #expect(try SimbiSettings.load(from: home.settingsFileURL) == settings)
    }
}

@Suite("SimbiHome override")
struct SimbiHomeOverrideTests {
    private let custom = URL(filePath: "/Users/someone/Notes/Simbi", directoryHint: .isDirectory)

    @Test("resolves to the default root when no override is set")
    func noOverrideResolvesToDefault() throws {
        try withTemporaryDefaults { defaults in
            #expect(SimbiHome.overrideRootURL(in: defaults) == nil)
            #expect(SimbiHome.resolvedRootURL(defaults: defaults) == SimbiHome.defaultRootURL)
        }
    }

    @Test("a chosen folder wins over the default root")
    func overrideWins() throws {
        try withTemporaryDefaults { defaults in
            SimbiHome.setRootURL(custom, in: defaults)

            #expect(SimbiHome.overrideRootURL(in: defaults) == custom.standardizedFileURL)
            #expect(SimbiHome.resolvedRootURL(defaults: defaults) == custom.standardizedFileURL)
        }
    }

    @Test("choosing the default folder again clears the override, however it is spelled")
    func defaultClears() throws {
        try withTemporaryDefaults { defaults in
            for spelling in [
                SimbiHome.defaultRootURL,
                URL(filePath: SimbiHome.defaultRootURL.path, directoryHint: .notDirectory),
            ] {
                SimbiHome.setRootURL(custom, in: defaults)
                SimbiHome.setRootURL(spelling, in: defaults)
                #expect(SimbiHome.overrideRootURL(in: defaults) == nil)
            }
        }
    }

    @Test("activeRootURL latches for the process: later override edits don't move it")
    func activeRootLatches() async {
        await #expect(processExitsWith: .success) {
            func choose(_ path: String) {
                // The argument domain is in-memory and read first.
                UserDefaults.standard.setVolatileDomain(
                    [SimbiHome.overrideRootDefaultsKey: path],
                    forName: UserDefaults.argumentDomain)
            }
            choose("/Users/someone/First")
            #expect(SimbiHome.activeRootURL.path == "/Users/someone/First")
            choose("/Users/someone/Second")
            #expect(SimbiHome.activeRootURL.path == "/Users/someone/First")
            #expect(SimbiHome().rootURL.path == "/Users/someone/First")
        }
    }
}

@Suite("SimbiSettings")
struct SimbiSettingsTests {
    @Test("round-trips through disk")
    func roundTrip() throws {
        let url = FileManager.default.temporaryDirectory
            .appending(path: "settings-\(UUID().uuidString).json")
        defer { try? FileManager.default.removeItem(at: url) }

        var settings = SimbiSettings.default
        settings.fixerModel = "gpt-5.4"
        settings.summaryModel = "gpt-5.4-mini"
        settings.titleModel = "gpt-5.4-mini"
        settings.fixerEffort = "high"
        settings.converterEffort = "low"
        settings.summaryEffort = "medium"
        settings.titleEffort = "low"
        settings.systemAudioEnabled = false
        settings.micDeviceUID = "BuiltInMicrophoneDevice"
        try settings.save(to: url)

        #expect(try SimbiSettings.load(from: url) == settings)
    }

    @Test("missing keys decode to defaults (forward compatibility)")
    func missingKeysDefault() throws {
        let decoded = try JSONDecoder().decode(SimbiSettings.self, from: Data("{}".utf8))
        #expect(decoded == .default)
    }

    @Test("legacy audioSource key migrates to the split source fields")
    func legacyAudioSource() throws {
        let micOnly = try JSONDecoder().decode(
            SimbiSettings.self, from: Data(#"{"audioSource":"mic"}"#.utf8))
        #expect(micOnly.micEnabled && !micOnly.systemAudioEnabled)

        let both = try JSONDecoder().decode(
            SimbiSettings.self, from: Data(#"{"audioSource":"micAndSystem"}"#.utf8))
        #expect(both.micEnabled && both.systemAudioEnabled)
    }

    @Test("both sources disabled on disk re-enables the mic")
    func bothDisabledFallsBackToMic() throws {
        let decoded = try JSONDecoder().decode(
            SimbiSettings.self,
            from: Data(#"{"micEnabled":false,"systemAudioEnabled":false}"#.utf8))
        #expect(decoded.micEnabled)
    }

    @Test("an update keeps the other settings, and never replaces a file it can't read")
    func update() throws {
        let home = SimbiHome(
            rootURL: FileManager.default.temporaryDirectory
                .appending(path: "simbi-settings-\(UUID().uuidString)", directoryHint: .isDirectory))
        defer { try? FileManager.default.removeItem(at: home.rootURL) }
        try home.bootstrap()
        try SimbiSettings.update(home: home) { $0.fixerModel = "gpt-5.4" }
        try SimbiSettings.update(home: home) { $0.micEnabled = false }
        let saved = try SimbiSettings.load(from: home.settingsFileURL)
        #expect(saved.fixerModel == "gpt-5.4")
        #expect(!saved.micEnabled)

        let typo = Data(#"{"fixerModel": "gpt-5.4",}}"#.utf8)
        try typo.write(to: home.settingsFileURL)
        #expect(throws: (any Error).self) {
            try SimbiSettings.update(home: home) { $0.micEnabled = true }
        }
        #expect(try Data(contentsOf: home.settingsFileURL) == typo)
    }
}
