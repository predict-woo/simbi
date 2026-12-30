import AVFoundation
import CodexKit
import Foundation
import Observation
import SimbiAudio
import SimbiKit

/// Owns the mic capture and recording pipeline for one open note and
/// exposes UI-facing state (Record/Stop/Resume with live
/// elapsed time and speaker indicator).
@MainActor
@Observable
public final class RecordingController {
    /// One controller (and pipeline) per note folder, however many times
    /// the note view is recreated — two pipelines writing one note's files
    /// would corrupt the timeline.
    static let registry = PerNoteRegistry<RecordingController>()

    public static func shared(noteFolderURL: URL) -> RecordingController {
        registry.value(for: noteFolderURL, make: RecordingController.init(noteFolderURL:))
    }

    /// Finishes every live recording, so that quitting loses none of what
    /// was said. Gives up after a while: what is left open then is closed by
    /// crash recovery the next time.
    static func finishAll(timeout: Duration = .seconds(10)) async {
        func live() -> [RecordingController] {
            registry.all.filter { $0.status == .recording || $0.status == .stopping }
        }
        for controller in live() where controller.status == .recording { controller.toggle() }
        let deadline = ContinuousClock.now.advanced(by: timeout)
        while !live().isEmpty, ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(20))
        }
    }

    /// True while THIS note is capturing. Read-only — never creates a
    /// controller as a side effect. The summary controller uses it to
    /// refuse generation triggers mid-recording.
    static func isCapturing(noteFolderURL: URL) -> Bool {
        registry[noteFolderURL]?.status.isCapturing ?? false
    }

    public enum Status: Equatable {
        case idle
        /// Requesting mic permission. Models come preloaded from
        /// `SpeechModelPool` (warmed at app launch); only the very first
        /// run may still download here.
        case preparing
        case recording
        case stopping
        case failed(String)

        /// Audio is (or is about to be) flowing — the window in which an app
        /// relaunch would cost the user their meeting.
        var isCapturing: Bool {
            switch self {
            case .preparing, .recording, .stopping: true
            case .idle, .failed: false
            }
        }
    }

    private(set) var status: Status = .idle {
        didSet { RecordingActivity.shared.refresh() }
    }
    /// Note-timeline seconds, live while recording.
    private(set) var elapsed: TimeInterval = 0
    /// Tentative live indicator slot ("Speaker N speaking…"), display-only.
    private(set) var tentativeSpeaker: Int?
    /// True when the note already has a recording (button says Resume).
    private(set) var hasRecording: Bool
    /// Recording sources (mic and system audio are chosen
    /// independently; at least one stays on — the UI disables the last
    /// active option). Defaults come from settings.json and changes persist
    /// back as the new default.
    var micEnabled: Bool {
        didSet { persistSources() }
    }
    /// Specific input device UID; nil follows the system default.
    var micDeviceUID: String? {
        didSet { persistSources() }
    }
    var systemAudioEnabled: Bool {
        didSet { persistSources() }
    }
    /// Set when system audio was asked for but couldn't start; the recording
    /// goes on with the mic only.
    private(set) var systemAudioFailure: String?
    /// The saved mic isn't connected; the system default stands in.
    private(set) var usingFallbackMic = false
    /// Sources that stopped delivering mid-recording and are being reopened.
    private(set) var interruptedSources: Set<MixedCapture.Source> = []

    /// Where the transcription of this note stands. On hold, the pane says
    /// why; the audio waits on disk.
    private(set) var transcription = TranscriptionStatus()

    /// Nothing captured is left to transcribe or to review.
    var isSettled: Bool {
        transcription.isComplete
            && (fixerActivity.status == .off || fixerActivity.status == .done)
    }

    /// Coarse fixer status (off/waiting/working/done) for the header button.
    let fixerActivity = FixerActivityModel()

    /// Fired after a clean stop (status back to .idle) so the summary
    /// controller can generate AI notes. Assigned by
    /// the note view; both controllers are app-lifetime singletons.
    var onRecordingStopped: (() -> Void)?

    /// Whether this note has a fixer thread (saved in state.json, or created
    /// this session). Drives the header button's visibility across relaunches.
    private(set) var hasFixerThread: Bool

    /// Exposed so the header's buttons can open per-note windows keyed by
    /// this URL.
    let noteFolderURL: URL
    private let pipeline: RecordingPipeline
    private var capture: MixedCapture?
    private var ingestTask: Task<Void, Never>?
    private var liveTask: Task<Void, Never>?
    private var transcriptionTask: Task<Void, Never>?
    /// Waits for the last cues after a stop.
    private var stoppedTask: Task<Void, Never>?
    private var watcher: FileTreeWatcher?

    public init(noteFolderURL: URL) {
        self.noteFolderURL = noteFolderURL
        self.pipeline = RecordingPipeline(
            noteFolderURL: noteFolderURL,
            transcriber: CodexServices.transcriber(),
            diarizer: NemotronStream())
        let state = NoteRecordingState.current(noteFolder: noteFolderURL)
        self.hasRecording = state.sessionCount > 0 || state.activeSession != nil
        self.hasFixerThread = state.fixerThreadId != nil
        self.elapsed = TimeInterval(state.totalSamples) / TimeInterval(CutConstants.sampleRate)
        let settings = SimbiSettings.current()
        self.micEnabled = settings.micEnabled
        self.micDeviceUID = settings.micDeviceUID
        self.systemAudioEnabled = settings.systemAudioEnabled
        watcher = FileTreeWatcher.observing(url: noteFolderURL) { [weak self] in
            self?.refreshFileState()
        }
        transcriptionTask = Task { [weak self, pipeline] in
            for await status in await pipeline.transcriptionUpdates() {
                self?.transcription = status
            }
        }
    }

    /// The note folder is about to move: see `NoteControllers.retire`.
    func retire() {
        watcher = nil
        onRecordingStopped = nil
        transcriptionTask?.cancel()
        stoppedTask?.cancel()
        Task { [pipeline] in await pipeline.retire() }
    }

    /// Renames a speaker throughout the transcript.
    func renameSpeaker(from: String, to: String) async throws {
        try await pipeline.renameSpeaker(from: from, to: to)
    }

    /// state.json is also plain-file state. Adopt external bookkeeping while
    /// idle; during capture the live pipeline remains its single writer.
    func refreshFileState() {
        guard !status.isCapturing else { return }
        let state = NoteRecordingState.current(noteFolder: noteFolderURL)
        hasRecording = state.sessionCount > 0 || state.activeSession != nil
        hasFixerThread = state.fixerThreadId != nil
        elapsed = TimeInterval(state.totalSamples) / TimeInterval(CutConstants.sampleRate)
    }

    /// Called when the note opens: transcribes cues an earlier run left on
    /// disk (signed out, or quit before the uploads finished).
    func resumePendingTranscription() {
        guard !status.isCapturing else { return }
        Task { [pipeline] in
            do {
                try await pipeline.resumePendingTranscription()
            } catch {
                Log.recording.error("resuming leftover transcription failed: \(error)")
            }
        }
    }

    private func persistSources() {
        do {
            try SimbiSettings.update {
                $0.micEnabled = micEnabled
                $0.micDeviceUID = micDeviceUID
                $0.systemAudioEnabled = systemAudioEnabled
            }
        } catch {
            Log.ui.error("persisting recording sources to settings.json failed: \(error)")
        }
    }

    /// Pipeline Inspector stream for this note's pipeline (the pipeline
    /// itself is private to the controller).
    public func inspectorUpdates() async -> AsyncStream<InspectorUpdate> {
        await pipeline.inspectorUpdates()
    }

    /// The header's sparkles button: open the note's fixer thread in the
    /// live thread viewer. Fixer viewers never archive on close; the thread
    /// stays resumable with full context.
    func openFixerViewer() {
        guard let threadId = NoteRecordingState.current(noteFolder: noteFolderURL).fixerThreadId
        else { return }
        ThreadViewerManager.shared.open(
            threadId: threadId,
            title: "Fixer: \(noteFolderURL.lastPathComponent)",
            noteFolderURL: noteFolderURL,
            archivesOnClose: false,
            isBusy: { [weak self] in self?.fixerActivity.status == .working })
    }

    public func toggle() {
        switch status {
        case .idle, .failed:
            Task { await start() }
        case .recording:
            Task { await stop() }
        case .preparing, .stopping:
            break
        }
    }

    private func start() async {
        status = .preparing
        // An import owns the note's timeline (state.json sessionCount /
        // totalSamples) while it runs; a concurrent recording would clobber
        // it. The other direction holds too: ImportController's worker
        // waits while this note is capturing.
        guard !ImportController.isImporting(noteFolderURL: noteFolderURL) else {
            status = .failed(
                "A file import is transcribing into this note. Wait for it to finish first.")
            return
        }
        // Record waits on the speaker model. If the launch-time warm-up
        // failed (first launch offline) or never ran, run it again now: it
        // retries the download, and the wait shows progress in the banner.
        switch SpeechModelPool.warmupState.phase {
        case .idle, .failed: SpeechModelPool.shared.warmUp()
        case .downloading, .ready: break
        }
        if micEnabled {
            guard await AVCaptureDevice.requestAccess(for: .audio) else {
                status = .failed("Microphone access denied. Enable it in System Settings.")
                return
            }
        }
        // Set once the pipeline has opened a session, so a capture failure
        // after that point closes it again (see the catch below).
        var pipelineStarted = false
        do {
            let fixer = CodexServices.fixer(noteFolderURL: noteFolderURL)
            await fixer?.setEventSink { [weak self] event in
                Task { @MainActor in self?.handle(event) }
            }
            await pipeline.attachFixer(fixer)
            try await pipeline.start()
            pipelineStarted = true
            let capture = MixedCapture()
            self.capture = capture
            interruptedSources = []
            let stream = try capture.start(
                config: .init(
                    micEnabled: micEnabled, micDeviceUID: micDeviceUID,
                    systemAudioEnabled: systemAudioEnabled),
                onInterruption: { [weak self] source, isOut in
                    Task { @MainActor in
                        if isOut {
                            self?.interruptedSources.insert(source)
                        } else {
                            self?.interruptedSources.remove(source)
                        }
                    }
                })
            systemAudioFailure = capture.systemAudioFailure
            usingFallbackMic =
                micEnabled && micDeviceUID.map { AudioInputDevices.deviceID(forUID: $0) == nil } == true
            status = .recording
            stoppedTask?.cancel()
            hasRecording = true

            liveTask = Task { [pipeline] in
                for await update in await pipeline.liveUpdates() {
                    self.elapsed = update.elapsed
                    self.tentativeSpeaker = update.tentativeSpeaker
                }
            }
            ingestTask = Task { [pipeline] in
                for await batch in stream {
                    do {
                        try await pipeline.ingest(samples: batch)
                    } catch {
                        await self.abortAfterIngestFailure(error)
                        break
                    }
                }
            }
        } catch {
            // Capture never started: release whatever did, and close the
            // session the pipeline opened. Left open, it would hold the
            // pipeline in "recording" and refuse every later Record until
            // a relaunch.
            capture?.stop()
            capture = nil
            if pipelineStarted {
                do {
                    try await pipeline.stop()
                } catch {
                    Log.recording.error("closing the session of a failed start failed: \(error)")
                }
            }
            Log.recording.error("recording could not start: \(String(reflecting: error))")
            if pipelineStarted, !micEnabled {
                // System-only has no mic to degrade to; the tap failing is
                // almost always the screen/system-audio TCC permission.
                status = .failed(
                    "System audio can't be recorded. Check the System Audio Recording permission "
                        + "in System Settings, or turn on the microphone.")
            } else {
                status = .failed("Recording couldn't start. \(error.localizedDescription)")
            }
        }
    }

    /// A write or upload-staging error mid-recording (disk full, audio.webm
    /// unwritable). Capture stops and the pipeline closes the session with
    /// what it has, releasing the model; left open, the pipeline would stay
    /// "recording" and refuse every later Record until a relaunch.
    private func abortAfterIngestFailure(_ error: Error) async {
        Log.recording.error("recording failed mid-session: \(error)")
        capture?.stop()
        capture = nil
        liveTask?.cancel()
        liveTask = nil
        do {
            try await pipeline.stop()
        } catch {
            Log.recording.error("closing the failed session failed: \(error)")
        }
        tentativeSpeaker = nil
        status = .failed("Recording stopped. \(error.localizedDescription)")
    }

    private func stop() async {
        status = .stopping
        capture?.stop()  // finishes the stream; ingest drains what's left
        await ingestTask?.value
        ingestTask = nil
        // An ingest failure while we waited already closed the session.
        if case .failed = status { return }
        liveTask?.cancel()
        liveTask = nil
        capture = nil
        do {
            try await pipeline.stop()
            status = .idle
            tentativeSpeaker = nil
            notifyStoppedOnceTranscribed()
        } catch {
            Log.recording.error("closing the session failed: \(error)")
            status = .failed("The end of the recording may be missing. \(error.localizedDescription)")
        }
    }

    /// Fires `onRecordingStopped` only once the last cues are in the
    /// transcript: `pipeline.stop()` returns while they are still uploading,
    /// and AI notes must not miss the last utterances. Offline or signed out
    /// that waits as long as it has to (the jobs behind the hook need
    /// ChatGPT too). A new recording drops the wait; its own stop fires.
    private func notifyStoppedOnceTranscribed() {
        stoppedTask?.cancel()
        stoppedTask = Task { [pipeline] in
            await pipeline.waitUntilTranscribed()
            guard !Task.isCancelled else { return }
            onRecordingStopped?()
        }
    }

    private func handle(_ event: FixerEvent) {
        if event == .threadReady { hasFixerThread = true }
        fixerActivity.handle(event)
    }
}
