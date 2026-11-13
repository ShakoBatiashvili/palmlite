/// Pauses phone control while the screen is locked (or another user is
/// active), so a phone can't type into the login window, and resumes when the
/// screen unlocks — but only if the lock did the pausing. A pause chosen by
/// the person at the Mac stays.
///
/// macOS can report one lock through several notifications, so repeated
/// locks and unlocks are harmless.
struct AutoPause: Equatable {
    /// Whether the current pause was caused by a lock.
    private(set) var pausedByLock = false

    /// The screen locked. Returns whether to pause now.
    mutating func screenLocked(isPaused: Bool) -> Bool {
        // Already paused, by hand or by an earlier lock notification: leave
        // the reason as it is.
        guard !isPaused else { return false }
        pausedByLock = true
        return true
    }

    /// The screen unlocked. Returns whether to resume now.
    mutating func screenUnlocked(isPaused: Bool) -> Bool {
        guard pausedByLock else { return false }
        pausedByLock = false
        return isPaused
    }

    /// The person paused or resumed by hand; their choice stands.
    mutating func changedByHand() {
        pausedByLock = false
    }
}
