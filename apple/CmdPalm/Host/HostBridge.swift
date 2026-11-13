import Foundation

/// A late-bound, weak reference to the core host, for services created
/// before it and called from other threads.
final class HostReference: @unchecked Sendable {
    private let lock = NSLock()
    private weak var value: CoreHost?

    var host: CoreHost? {
        get { lock.withLock { value } }
        set { lock.withLock { value = newValue } }
    }
}

/// Answers the core's requests for things only macOS frameworks can do. The
/// core calls these from its network threads, never the main thread.
final class HostBridge: HostDelegate, Sendable {
    let volume: AudioVolume
    private let events: @Sendable (HostEvent) -> Void

    init(volume: AudioVolume, events: @escaping @Sendable (HostEvent) -> Void) {
        self.volume = volume
        self.events = events
    }

    func onEvent(event: HostEvent) { events(event) }

    func setVolume(value: Float?, muted: Bool?) { volume.set(value: value, muted: muted) }
}
