import AppKit

/// Reports when this Mac's screen locks or unlocks, and when this user's
/// session is switched away from (fast user switching) or back.
@MainActor
enum ScreenLock {
    static let lockedNotification = Notification.Name("com.apple.screenIsLocked")
    static let unlockedNotification = Notification.Name("com.apple.screenIsUnlocked")

    /// Whether the screen is locked right now, for when phone control turns
    /// on: the notifications only report changes.
    static var isLocked: Bool {
        guard let session = CGSessionCopyCurrentDictionary() as? [String: Any] else { return false }
        return session["CGSSessionScreenIsLocked"] as? Bool ?? false
    }

    /// Calls `handler(true)` on a lock or session switch away, and
    /// `handler(false)` when the person is back. The same change can arrive
    /// more than once. Keep the returned observers for as long as needed.
    static func observe(_ handler: @escaping @MainActor (_ locked: Bool) -> Void) -> [NSObjectProtocol] {
        let observer = LockObserver(handler)
        // AppKit holds back distributed notifications while an app is inactive,
        // which a menu bar app nearly always is, so ask for them at once.
        let distributed = DistributedNotificationCenter.default()
        distributed.addObserver(
            observer, selector: #selector(LockObserver.locked(_:)),
            name: lockedNotification, object: nil, suspensionBehavior: .deliverImmediately
        )
        distributed.addObserver(
            observer, selector: #selector(LockObserver.unlocked(_:)),
            name: unlockedNotification, object: nil, suspensionBehavior: .deliverImmediately
        )

        let workspace = NSWorkspace.shared.notificationCenter
        let resigned = workspace.addObserver(forName: NSWorkspace.sessionDidResignActiveNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { handler(true) }
        }
        let became = workspace.addObserver(forName: NSWorkspace.sessionDidBecomeActiveNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { handler(false) }
        }
        return [observer, resigned, became]
    }
}

private final class LockObserver: NSObject {
    private let handler: @MainActor (Bool) -> Void

    init(_ handler: @escaping @MainActor (Bool) -> Void) {
        self.handler = handler
    }

    @objc func locked(_ notification: Notification) { report(true) }

    @objc func unlocked(_ notification: Notification) { report(false) }

    /// Through the main queue, so a lock and the unlock after it keep their order.
    private func report(_ locked: Bool) {
        let handler = handler
        DispatchQueue.main.async {
            MainActor.assumeIsolated { handler(locked) }
        }
    }
}
