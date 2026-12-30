import Foundation
import Testing

@testable import SimbiKit

@Suite struct OnboardingStateTests {
    @Test func neededUntilMarkedCompleted() throws {
        try withTemporaryDefaults { defaults in
            #expect(OnboardingState.isNeeded(defaults: defaults))
            OnboardingState.markCompleted(defaults: defaults)
            #expect(!OnboardingState.isNeeded(defaults: defaults))
            #expect(
                defaults.integer(forKey: OnboardingState.completedVersionDefaultsKey)
                    == OnboardingState.currentVersion)
        }
    }

    @Test func staleVersionCountsAsNeeded() throws {
        try withTemporaryDefaults { defaults in
            defaults.set(
                OnboardingState.currentVersion - 1,
                forKey: OnboardingState.completedVersionDefaultsKey)
            #expect(OnboardingState.isNeeded(defaults: defaults))
        }
    }

    @Test func applyBootstrapsChosenRootAndMergesModels() throws {
        try withTemporaryDefaults { defaults in
            let root = FileManager.default.temporaryDirectory
                .appending(path: "onboarding-apply-\(UUID().uuidString)", directoryHint: .isDirectory)
            defer { try? FileManager.default.removeItem(at: root) }

            var draft = OnboardingState.Draft(rootURL: root)
            draft[.fixer].model = "gpt-5.2-codex"
            draft[.summary].effort = "high"
            try OnboardingState.apply(draft, defaults: defaults)

            // Non-default root persisted as the override.
            #expect(SimbiHome.overrideRootURL(in: defaults) == root.standardizedFileURL)
            // Home bootstrapped and the draft merged into settings.
            let home = SimbiHome(rootURL: root)
            let saved = try SimbiSettings.load(from: home.settingsFileURL)
            #expect(saved.fixerModel == "gpt-5.2-codex")
            #expect(saved.summaryEffort == "high")
            // Untouched fields keep their defaults.
            #expect(saved.micEnabled && saved.systemAudioEnabled)
        }
    }
}
