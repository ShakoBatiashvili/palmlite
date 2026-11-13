import AppKit
import ApplicationServices
import Observation

/// Tracks the Accessibility permission PalmLite depends on.
@MainActor
@Observable
final class Permissions {
    /// Accessibility, which lets PalmLite post keyboard and mouse events.
    private(set) var canControl = Permissions.isTrusted()

    @ObservationIgnored var onChange: (() -> Void)?
    @ObservationIgnored private var timer: Timer?
    @ObservationIgnored private var activation: NSObjectProtocol?

    /// `CGPreflightPostEventAccess` keeps returning its first answer until the
    /// app relaunches, so a grant made in System Settings would go unnoticed.
    /// The Accessibility trust check reflects changes immediately.
    nonisolated static func isTrusted() -> Bool {
        AXIsProcessTrusted()
    }

    func startMonitoring() {
        guard timer == nil else { return }
        // There is no notification for this; polling is cheap.
        let timer = Timer(timeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh() }
        }
        timer.tolerance = 0.3
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
        // Coming back from System Settings should update at once.
        activation = NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh() }
        }
    }

    func refresh() {
        let control = Self.isTrusted()
        guard control != canControl else { return }
        canControl = control
        onChange?()
    }

    /// Shows the system prompt (first time) and opens the Accessibility list.
    func requestControl() {
        // Adds PalmLite to the Accessibility list so there is a switch to turn
        // on. Its answer can be stale, like CGPreflightPostEventAccess.
        _ = CGRequestPostEventAccess()
        if !Self.isTrusted() {
            Self.openSettings("Privacy_Accessibility")
        }
        refresh()
    }

    static func openSettings(_ anchor: String) {
        guard let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?\(anchor)") else { return }
        NSWorkspace.shared.open(url)
    }
}
