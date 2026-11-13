import AppKit
import Network
import Observation

/// Owns the core host and mirrors its state for the UI.
///
/// Phone control is off until the person turns it on. It turns itself off
/// when the Mac's network changes, and pauses while the screen is locked.
@MainActor
@Observable
final class HostController {
    enum Status: Equatable {
        case starting
        case running(port: UInt16)
        case stopped
        case failed(String)
    }

    /// What the server is doing right now.
    private(set) var status: Status = .stopped
    /// Whether phone control is on, as last asked for. It changes at once,
    /// while `status` follows when the server has started or stopped.
    private(set) var isOn = false
    private(set) var pairing: PairingInfo?
    private(set) var pairingExpiry = Date.distantPast
    private(set) var connected: [ConnectedDevice] = []
    private(set) var trusted: [TrustedDevice] = []
    private(set) var paused = false
    private(set) var autoPause = AutoPause()
    private(set) var preferredPortTaken = false
    /// SHA-256 fingerprint of the certificate phones install. Empty until
    /// phone control has been on since launch: the core loads (or first
    /// creates) the certificate when the server starts.
    private(set) var certificateFingerprint = ""
    /// The latest message for the person at the Mac, such as a missing permission.
    var notice: String?
    /// Name of the most recently paired device, for the welcome guide.
    private(set) var lastPaired: String?

    let preferences: Preferences
    let permissions: Permissions

    @ObservationIgnored private let reference = HostReference()
    @ObservationIgnored private var host: CoreHost!
    @ObservationIgnored private var bridge: HostBridge!
    @ObservationIgnored private var configuredPort: Int
    @ObservationIgnored private var observers: [NSObjectProtocol] = []
    @ObservationIgnored private var pairingTimer: Timer?
    /// Starts, stops and restarts run one after another, so two quick
    /// changes can't interleave and leave the server in the wrong state.
    @ObservationIgnored private var lifecycle: Task<Void, Never>?
    /// Bumped by every start, stop and restart, so a failure from an older
    /// request can't undo a newer one.
    @ObservationIgnored private var generation = 0
    /// The stop half of a restart reports Stopped; the server isn't off.
    @ObservationIgnored private var pendingRestarts = 0
    @ObservationIgnored private let network = NWPathMonitor()
    @ObservationIgnored private var networkGuard = NetworkGuard()
    @ObservationIgnored private var networkRecheck: Task<Void, Never>?

    init(preferences: Preferences, permissions: Permissions) {
        self.preferences = preferences
        self.permissions = permissions
        configuredPort = preferences.port

        let reference = reference
        let volume = AudioVolume { state in
            if let state {
                reference.host?.setVolumeState(value: state.value, muted: state.muted)
            } else {
                reference.host?.clearVolumeState()
            }
        }
        bridge = HostBridge(volume: volume) { [weak self] event in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.handle(event) }
            }
        }
        try? FileManager.default.createDirectory(at: SystemInfo.dataDirectory, withIntermediateDirectories: true)
        host = CoreHost(config: makeConfig(), delegate: bridge)
        reference.host = host

        preferences.onChange = { [weak self] in self?.preferencesChanged() }
        permissions.onChange = { [weak self] in self?.permissionsChanged() }
        observeSystem()
        volume.start()
        trusted = host.trustedDevices()
    }

    var isRunning: Bool {
        if case .running = status { return true }
        return false
    }

    var port: UInt16? {
        if case let .running(port) = status { return port }
        return nil
    }

    // MARK: Phone control

    func setOn(_ on: Bool) {
        if on { start() } else { stop() }
    }

    func start() {
        guard !isOn else { return }
        isOn = true
        if notice == NetworkGuard.notice || notice == Self.sleptNotice { notice = nil }
        status = .starting
        enqueue { host in _ = try host.start() }
    }

    func stop() {
        guard isOn else { return }
        isOn = false
        enqueue { host in host.stop() }
    }

    /// Applies a new port while phone control is on.
    private func restart() {
        pendingRestarts += 1
        status = .starting
        enqueue(restart: true) { host in
            host.stop()
            _ = try host.start()
        }
    }

    private func enqueue(restart: Bool = false, _ work: @escaping @Sendable (CoreHost) throws -> Void) {
        generation += 1
        let request = generation
        let host = host!
        let previous = lifecycle
        lifecycle = Task.detached {
            await previous?.value
            var failure: String?
            do {
                try work(host)
            } catch {
                failure = Self.describe(error)
            }
            // Events are delivered on the main queue, so the server's own
            // Started or Stopped event has been handled by the time this runs.
            await MainActor.run { [weak self] in
                self?.finished(request: request, restart: restart, failure: failure)
            }
        }
    }

    private func finished(request: Int, restart: Bool, failure: String?) {
        if restart { pendingRestarts -= 1 }
        guard let failure, request == generation else { return }
        isOn = false
        status = .failed(failure)
    }

    private nonisolated static func describe(_ error: Error) -> String {
        if let error = error as? HostError, case let .Failed(message) = error { return message }
        return error.localizedDescription
    }

    /// Stops serving and releases anything the phone was holding down, before
    /// the app quits.
    func shutdown() {
        network.cancel()
        networkRecheck?.cancel()
        host.stop()
    }

    // MARK: Actions

    /// Pause or resume by hand. This choice outlasts screen locks.
    func setPaused(_ paused: Bool) {
        autoPause.changedByHand()
        applyPaused(paused)
    }

    private func applyPaused(_ paused: Bool) {
        host.setPaused(paused: paused)
        self.paused = host.isPaused()
    }

    func refreshPairing() {
        let info = host.pairingInfo()
        pairing = info
        if !info.caFingerprint.isEmpty { certificateFingerprint = info.caFingerprint }
        pairingExpiry = Date().addingTimeInterval(TimeInterval(info.expiresInSecs))
        if isRunning {
            schedulePairingRefresh(after: TimeInterval(info.expiresInSecs))
        } else {
            pairingTimer?.invalidate()
            pairingTimer = nil
        }
    }

    func renewPairing() {
        host.renewPairing()
        refreshPairing()
    }

    func disconnect(_ device: ConnectedDevice) {
        host.disconnect(session: device.session)
    }

    func forget(_ device: TrustedDevice) {
        host.forgetDevice(id: device.id)
    }

    func forgetAllDevices() {
        host.forgetAllDevices()
    }

    func rename(_ device: TrustedDevice, to name: String) {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name != device.name else { return }
        host.renameDevice(id: device.id, name: name)
    }

    /// Re-reads the paired devices; the core forgets those unused for 30 days.
    func refreshTrusted() {
        trusted = host.trustedDevices()
    }

    /// The certificate authority phones install, DER-encoded. Empty until
    /// phone control has been on since launch.
    func certificate() -> Data { host.caCertificate() }

    // MARK: Events

    private func handle(_ event: HostEvent) {
        switch event {
        case let .started(port, taken):
            status = .running(port: port)
            preferredPortTaken = taken
            paused = host.isPaused()
            refreshPairing()
            networkGuard.arm(addresses: networkFingerprint())
            // Turned on while the screen was locked, or a lock notice was missed.
            if ScreenLock.isLocked { screenLockChanged(locked: true) }
            sendSystemState()
        case .stopped:
            status = pendingRestarts > 0 ? .starting : .stopped
            connected = []
            networkGuard.disarm()
            pairingTimer?.invalidate()
            pairingTimer = nil
        case .failed:
            // start() also throws this error, which `finished` reports.
            break
        case .sessionsChanged:
            connected = host.connectedDevices()
            // People change key repeat in System Settings while connected.
            sendInputTiming()
        case .devicesChanged:
            trusted = host.trustedDevices()
            connected = host.connectedDevices()
        case .pairingChanged:
            refreshPairing()
            // The core also reports address changes (it checks every few
            // seconds), a backstop should a network path update be missed.
            checkNetwork()
        case let .paired(name):
            lastPaired = name
            trusted = host.trustedDevices()
            refreshPairing()
        case let .notice(message):
            notice = message
        }
    }

    private func preferencesChanged() {
        let portChanged = preferences.port != configuredPort
        configuredPort = preferences.port
        // Applied now, not by a queued task, so the port is in place before
        // the restart below starts the server again.
        host.updateConfig(config: makeConfig())
        if portChanged, isOn {
            restart()
        } else {
            refreshPairing()
        }
    }

    private func permissionsChanged() {
        host.permissionChanged()
        if permissions.canControl, notice?.contains("Accessibility") == true { notice = nil }
    }

    private func makeConfig() -> HostConfig {
        HostConfig(
            port: UInt16(preferences.port),
            dataDir: SystemInfo.dataDirectory.path,
            webRoot: SystemInfo.webRoot?.path ?? "",
            hostName: SystemInfo.bonjourHostName,
            computerName: SystemInfo.computerName,
            appVersion: SystemInfo.appVersion,
            linkHost: preferences.linkHost
        )
    }

    // MARK: System state

    private func sendSystemState() {
        sendLayout()
        sendInputTiming()
        if let state = bridge.volume.current() {
            host.setVolumeState(value: state.value, muted: state.muted)
        }
    }

    private func sendLayout() {
        guard let layout = KeyboardLayouts.current() else { return }
        host.setLayout(layout: layout)
    }

    private func sendInputTiming() {
        let timing = SystemInfo.inputTiming
        host.setInputTiming(repeatDelayMs: timing.repeatDelay, repeatIntervalMs: timing.repeatInterval, doubleClickMs: timing.doubleClick)
    }

    private func schedulePairingRefresh(after seconds: TimeInterval) {
        pairingTimer?.invalidate()
        // Whole seconds round down, so 0 means the code expires within a second.
        let timer = Timer(timeInterval: max(seconds, 1) + 0.25, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshPairing() }
        }
        RunLoop.main.add(timer, forMode: .common)
        pairingTimer = timer
    }

    private func observeSystem() {
        observers.append(KeyboardLayouts.observe { [weak self] in self?.sendLayout() })
        observers += ScreenLock.observe { [weak self] locked in self?.screenLockChanged(locked: locked) }
        // A laptop closed at home and opened elsewhere always sleeps in between,
        // whatever its addresses look like afterwards.
        observers.append(NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.didWake() }
        })

        // Host and computer names can change in System Settings → Sharing.
        observers.append(NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshNames() }
        })

        // Joining a network can also change the Bonjour name, such as to
        // Studio-2.local when another Mac already uses Studio.local.
        network.pathUpdateHandler = { [weak self] _ in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.networkChanged() }
            }
        }
        network.start(queue: DispatchQueue(label: "local.palmlite.network"))
    }

    private func refreshNames() {
        host.updateConfig(config: makeConfig())
        if isRunning { refreshPairing() }
    }

    private func networkChanged() {
        refreshNames()
        checkNetwork()
        // Addresses can settle a moment after the path changes, so look again.
        networkRecheck?.cancel()
        networkRecheck = Task { [weak self] in
            try? await Task.sleep(for: .seconds(3))
            guard !Task.isCancelled else { return }
            self?.checkNetwork()
        }
    }

    /// Turns phone control off if the Mac's addresses differ from when it
    /// started, so it never keeps listening on a network it wasn't turned on for.
    private func checkNetwork() {
        guard isOn, isRunning, networkGuard.isArmed else { return }
        let addresses = networkFingerprint()
        guard networkGuard.shouldStop(currentAddresses: addresses) else { return }
        networkGuard.disarm()
        stop()
        notice = NetworkGuard.notice
    }

    static let sleptNotice = "Phone control turned off because this Mac slept."

    private func didWake() {
        guard isOn else { return }
        stop()
        notice = Self.sleptNotice
    }

    private func screenLockChanged(locked: Bool) {
        let isPaused = host.isPaused()
        let change = locked ? autoPause.screenLocked(isPaused: isPaused) : autoPause.screenUnlocked(isPaused: isPaused)
        if change { applyPaused(locked) }
    }
}
