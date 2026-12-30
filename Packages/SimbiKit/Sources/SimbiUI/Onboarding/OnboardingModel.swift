import AppKit
import CodexKit
import Foundation
import Observation
import SimbiAudio
import SimbiKit

/// Coordinator for the first-run wizard:
/// owns
/// the pure flow, the draft, and the live gate sources; the views only
/// render and call intents. Nothing persists until `finish()`.
@MainActor @Observable
final class OnboardingModel {
    private(set) var flow = OnboardingFlow()
    var draft = OnboardingState.Draft()
    let permissions = OnboardingPermissions()
    let codexSetup = CodexSetupModel.shared
    private(set) var models: [CodexModels.Model] = []
    private(set) var modelsUnavailable = false
    /// Non-nil while the Finish apply has failed; shown as a StatusBanner.
    private(set) var applyError: String?
    /// True once Finish succeeded; SimbiRootView flips to the main UI.
    private(set) var completed = false

    static let repoURL = URL(string: "https://github.com/predict-woo/simbi")!

    /// Reopened over a running app (Help > Welcome to Simbi): the root is
    /// already latched, so the folder step is read-only and Finish only
    /// saves settings.
    let isRerun: Bool
    /// The chosen folder has no model choices of its own yet, so the agents
    /// start from what suits the user's plan.
    private var usesPlanDefaults = false
    private var planType: String?

    var step: OnboardingStep { flow.step }
    var canContinue: Bool { flow.canAdvance() }
    var isFinal: Bool { flow.isFinal }

    init() {
        isRerun = OnboardingPresenter.shared.isRerun
        // A version-bump re-onboard on an existing install must show the
        // folder actually in use, not the factory default.
        // `resolvedRootURL()` reads the stored override without touching the
        // `activeRootURL` latch.
        chooseRoot(isRerun ? SimbiHome.activeRootURL : SimbiHome.resolvedRootURL())
        // The big download starts the moment the wizard exists, so the
        // download step near the end is usually already green. Preview
        // mode fakes readiness instead of touching the network.
        if !Flags.uiPreviewOnboarding {
            SpeechModelPool.shared.warmUp()
        }
        syncGates()
    }

    /// Starts the draft over for this folder. One that Simbi used before
    /// brings its model choices along, so Finish never replaces them.
    /// NOTE: reads the folder directly, never `SimbiHome()`: the first-run
    /// path must not latch `activeRootURL` before apply.
    func chooseRoot(_ rootURL: URL) {
        let settings = try? SimbiSettings.load(
            from: SimbiHome(rootURL: rootURL).settingsFileURL)
        draft = OnboardingState.Draft(rootURL: rootURL)
        if let settings {
            for role in AgentRole.allCases { draft[role] = settings[role] }
        }
        usesPlanDefaults = !isRerun && settings == nil
    }

    func advance() {
        syncGates()
        flow.advance()
    }

    func goBack() {
        applyError = nil
        flow.goBack()
    }

    /// Re-reads every gate from its live source. Cheap; called by the
    /// steps' pollers and before any advance.
    func syncGates() {
        flow.gates.micGranted = permissions.mic == .granted
        flow.gates.systemAudioGranted = permissions.systemAudio == .granted
        flow.gates.codexConnected = codexSetup.state == .connected
        if !Flags.uiPreviewOnboarding {
            flow.gates.modelsReady = SpeechModelPool.warmupState.phase == .ready
        }
    }

    /// 1 Hz gate re-sync while a step is visible (the download step's
    /// Continue button enables itself); cancellation on disappear stops it.
    func pollGates() async {
        while !Task.isCancelled {
            syncGates()
            try? await Task.sleep(for: .seconds(1))
        }
    }

    /// Model list for the agents step; Codex is connected by the time
    /// this step shows, but failure still degrades to Default-only.
    func fetchModels() async {
        if models.isEmpty {
            if usesPlanDefaults {
                planType =
                    try? await CodexAccountStatus.fetchAccount(client: CodexServices.appServer)?
                    .planType
            }
            models = await CodexModels.availableModels(client: CodexServices.appServer)
            modelsUnavailable = models.isEmpty
        }
        applyPlanDefaults()
    }

    private func applyPlanDefaults() {
        guard usesPlanDefaults, !models.isEmpty else { return }
        usesPlanDefaults = false
        let choice = Self.defaultChoice(for: planType)
        // A model the account doesn't offer would fail every agent.
        guard models.contains(where: { $0.id == choice.model }) else { return }
        for role in AgentRole.allCases where draft[role] == ModelChoice() {
            draft[role] = choice
        }
    }

    nonisolated static func defaultChoice(for planType: String?) -> ModelChoice {
        switch planType?.lowercased() {
        case "prolite", "pro", "self_serve_business_usage_based", "ent26",
            "enterprise_cbp_automation", "enterprise_cbp_usage_based":
            ModelChoice(model: "gpt-6-sol", effort: "high")
        case "plus", "team", "self_serve_business_prolite", "business", "enterprise", "edu":
            ModelChoice(model: "gpt-6-luna", effort: "high")
        default:
            ModelChoice(model: "gpt-6-luna", effort: "medium")
        }
    }

    func retryDownload() {
        if Flags.uiPreviewOnboarding {
            flow.gates.modelsReady = true
            return
        }
        SpeechModelPool.shared.warmUp()
    }

    func finish() {
        if Flags.uiPreviewOnboarding {
            // Design review must never persist anything.
            completed = true
            OnboardingPresenter.shared.dismiss()
            return
        }
        if isRerun {
            // The root is latched for this process; only settings changes
            // apply live. A folder change follows the Settings relaunch
            // path instead of the first-run bootstrap.
            do {
                try SimbiSettings.update {
                    for role in AgentRole.allCases { $0[role] = draft[role] }
                }
            } catch {
                Log.ui.error("saving onboarding model choices failed: \(error)")
            }
            completed = true
            OnboardingPresenter.shared.dismiss()
            return
        }
        do {
            try OnboardingState.apply(draft)
            OnboardingState.markCompleted()
            applyError = nil
            completed = true
            OnboardingPresenter.shared.dismiss()
        } catch {
            applyError = "Could not set up the notes folder: \(error.localizedDescription)"
        }
    }

    func openGitHub() {
        NSWorkspace.shared.open(Self.repoURL)
    }
}
