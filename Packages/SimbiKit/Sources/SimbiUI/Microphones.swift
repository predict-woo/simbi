import Observation
import SimbiAudio

/// The connected microphones, for the pickers. Asking CoreAudio takes too
/// long to do while drawing a view (hundreds of milliseconds the first time).
@MainActor
@Observable
final class Microphones {
    static let shared = Microphones()

    private(set) var connected: [AudioInputDevice] = []

    private init() {
        Task {
            for await devices in AudioInputDevices.updates() {
                connected = devices
            }
        }
    }
}
