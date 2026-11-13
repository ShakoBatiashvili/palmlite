import AppKit
import Testing
@testable import PalmLite

@Suite @MainActor struct KeyboardLayoutTests {
    @Test func readsTheActiveLayout() throws {
        let layout = try #require(KeyboardLayouts.current())
        #expect(!layout.id.isEmpty)
        #expect(layout.keys.count > 40)
        // Every layout has a space-free, printable base level for most keys.
        #expect(layout.keys.filter { !$0.base.isEmpty }.count > 40)
        #expect(layout.keys.allSatisfy { !$0.base.contains("\r") && !$0.base.contains("\t") })
        #expect(!layout.keys.contains { [0x24, 0x30, 0x31].contains($0.code) })
    }
}

@Suite @MainActor struct PreferencesTests {
    private func withDefaults(_ body: (UserDefaults) throws -> Void) throws {
        let suite = "local.palmlite.tests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        try body(defaults)
    }

    @Test func rejectsPrivilegedAndInvalidPorts() {
        #expect(Preferences.validPort(80) == nil)
        #expect(Preferences.validPort(0) == nil)
        #expect(Preferences.validPort(70_000) == nil)
        #expect(Preferences.validPort(1024) == 1024)
        #expect(Preferences.validPort(8790) == 8790)
    }

    @Test func storesChangesAndNotifies() throws {
        try withDefaults { defaults in
            let preferences = Preferences(defaults: defaults)
            #expect(preferences.port == Preferences.defaultPort)
            var changes = 0
            preferences.onChange = { changes += 1 }
            preferences.port = 9000
            preferences.linkAddress = .ipAddress
            preferences.onboarded = true
            preferences.logLevel = .debug
            #expect(changes == 2, "only settings the host uses notify")

            let reloaded = Preferences(defaults: defaults)
            #expect(reloaded.port == 9000)
            #expect(reloaded.linkAddress == .ipAddress)
            #expect(reloaded.linkHost == .ipAddress)
            #expect(reloaded.onboarded)
            #expect(reloaded.logLevel == .debug)
        }
    }

    @Test func ignoresStoredValuesItNoLongerUnderstands() throws {
        try withDefaults { defaults in
            defaults.set("custom", forKey: "linkAddress")
            defaults.set(80, forKey: "port")
            let preferences = Preferences(defaults: defaults)
            #expect(preferences.linkAddress == .hostName)
            #expect(preferences.port == Preferences.defaultPort)
        }
    }

    @Test func defaultsToTheBonjourName() throws {
        try withDefaults { defaults in
            #expect(Preferences(defaults: defaults).linkAddress == .hostName)
            #expect(Preferences(defaults: defaults).linkHost == .hostName)
        }
    }
}

@Suite @MainActor struct LinkAddressTests {
    @Test func picksTheHostForEachChoice() {
        let addresses = ["192.168.1.5", "10.0.0.2"]
        #expect(Preferences.LinkAddress.hostName.host(hostName: "Studio.local.", addresses: addresses) == "Studio.local")
        #expect(Preferences.LinkAddress.hostName.host(hostName: "  ", addresses: addresses) == nil)
        #expect(Preferences.LinkAddress.ipAddress.host(hostName: "Studio.local", addresses: addresses) == "192.168.1.5")
        #expect(Preferences.LinkAddress.ipAddress.host(hostName: "Studio.local", addresses: []) == nil)
    }

    @Test func labelsIncludeTheHostWhenKnown() {
        #expect(Preferences.LinkAddress.hostName.label(hostName: "Studio.local", addresses: []) == "Bonjour Name (Studio.local)")
        #expect(Preferences.LinkAddress.ipAddress.label(hostName: "Studio.local", addresses: ["192.168.1.5"]) == "IP Address (192.168.1.5)")
        #expect(Preferences.LinkAddress.ipAddress.label(hostName: "Studio.local", addresses: []) == "IP Address")
    }
}

@Suite struct NetworkGuardTests {
    @Test func doesNothingUntilTheServerStarts() {
        let guardian = NetworkGuard()
        #expect(!guardian.isArmed)
        #expect(!guardian.shouldStop(currentAddresses: []))
        #expect(!guardian.shouldStop(currentAddresses: ["192.168.1.5"]))
    }

    @Test func keepsRunningOnTheSameNetwork() {
        var guardian = NetworkGuard()
        guardian.arm(addresses: ["192.168.1.5", "10.0.0.2"])
        #expect(guardian.isArmed)
        #expect(!guardian.shouldStop(currentAddresses: ["192.168.1.5", "10.0.0.2"]))
        #expect(!guardian.shouldStop(currentAddresses: ["10.0.0.2", "192.168.1.5"]), "order doesn't matter")
        #expect(!guardian.shouldStop(currentAddresses: ["10.0.0.2", "192.168.1.5", "10.0.0.2"]), "duplicates don't matter")
    }

    @Test func stopsWhenTheAddressesChange() {
        var guardian = NetworkGuard()
        guardian.arm(addresses: ["192.168.1.5"])
        #expect(guardian.shouldStop(currentAddresses: ["192.168.2.7"]), "another network")
        #expect(guardian.shouldStop(currentAddresses: []), "network lost")
        #expect(guardian.shouldStop(currentAddresses: ["192.168.1.5", "10.0.0.2"]), "another network joined")
    }

    @Test func stopsWhenAMacWithoutANetworkJoinsOne() {
        var guardian = NetworkGuard()
        guardian.arm(addresses: [])
        #expect(!guardian.shouldStop(currentAddresses: []))
        #expect(guardian.shouldStop(currentAddresses: ["192.168.1.5"]))
    }

    @Test func forgetsTheNetworkWhenTheServerStops() {
        var guardian = NetworkGuard()
        guardian.arm(addresses: ["192.168.1.5"])
        guardian.disarm()
        #expect(!guardian.isArmed)
        #expect(!guardian.shouldStop(currentAddresses: []))
        // Starting again on the new network takes that as the baseline.
        guardian.arm(addresses: ["10.0.0.2"])
        #expect(!guardian.shouldStop(currentAddresses: ["10.0.0.2"]))
        #expect(guardian.shouldStop(currentAddresses: ["192.168.1.5"]))
    }
}

@Suite struct AutoPauseTests {
    /// Plays lock events against a paused flag the way HostController does.
    private struct Harness {
        var autoPause = AutoPause()
        var paused = false

        mutating func lock() {
            if autoPause.screenLocked(isPaused: paused) { paused = true }
        }

        mutating func unlock() {
            if autoPause.screenUnlocked(isPaused: paused) { paused = false }
        }

        mutating func setByHand(_ value: Bool) {
            autoPause.changedByHand()
            paused = value
        }
    }

    @Test func pausesOnLockAndResumesOnUnlock() {
        var harness = Harness()
        harness.lock()
        #expect(harness.paused)
        #expect(harness.autoPause.pausedByLock)
        harness.unlock()
        #expect(!harness.paused)
        #expect(!harness.autoPause.pausedByLock)
    }

    @Test func aPauseChosenByHandSurvivesTheLock() {
        var harness = Harness()
        harness.setByHand(true)
        harness.lock()
        #expect(harness.paused)
        #expect(!harness.autoPause.pausedByLock)
        harness.unlock()
        #expect(harness.paused, "the person paused it, so unlocking leaves it paused")
    }

    @Test func repeatedNotificationsAreHarmless() {
        var harness = Harness()
        // A lock can arrive as both screenIsLocked and a session switch.
        harness.lock()
        harness.lock()
        #expect(harness.paused)
        #expect(harness.autoPause.pausedByLock, "the second lock must not forget who paused")
        harness.unlock()
        #expect(!harness.paused)
        harness.unlock()
        #expect(!harness.paused)
    }

    @Test func unlockWithoutALockChangesNothing() {
        var harness = Harness()
        harness.unlock()
        #expect(!harness.paused)
        harness.setByHand(true)
        harness.unlock()
        #expect(harness.paused)
    }

    @Test func aChangeByHandWhileLockedWins() {
        var harness = Harness()
        harness.lock()
        // Resumed by hand while the lock's pause was in effect.
        harness.setByHand(false)
        harness.unlock()
        #expect(!harness.paused)
        // Paused by hand while locked: the unlock must not resume.
        harness.lock()
        harness.setByHand(true)
        harness.unlock()
        #expect(harness.paused)
    }

    @Test func resumeIsSkippedIfSomethingElseAlreadyResumed() {
        var autoPause = AutoPause()
        let pause = autoPause.screenLocked(isPaused: false)
        #expect(pause)
        // Not paused any more by the time the unlock arrives.
        let resume = autoPause.screenUnlocked(isPaused: false)
        #expect(!resume)
        #expect(!autoPause.pausedByLock)
    }
}

@Suite struct DeviceTextTests {
    @Test func showsTheTimeTodayAndTheDateBefore() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try #require(TimeZone(identifier: "UTC"))
        let now = Date(timeIntervalSince1970: 1_767_268_800)
        let earlier = now.addingTimeInterval(-60)
        let lastWeek = now.addingTimeInterval(-7 * 86_400)
        #expect(DeviceText.connectedSince(earlier, now: now, calendar: calendar).hasPrefix("Since "))
        #expect(DeviceText.connectedSince(earlier, now: now, calendar: calendar) == "Since \(earlier.formatted(date: .omitted, time: .shortened))")
        #expect(DeviceText.connectedSince(lastWeek, now: now, calendar: calendar) == "Since \(lastWeek.formatted(.dateTime.month(.abbreviated).day()))")
    }
}

@Suite struct LoginItemTests {
    @Test func refusesCopiesThatAreGoneAfterARestart() {
        // A mounted disk image is a read-only volume.
        #expect(LoginItem.locationProblem(path: "/Volumes/PalmLite 0.8.0/PalmLite.app", onReadOnlyVolume: true) != nil)
        let translocated = "/private/var/folders/ab/T/AppTranslocation/1234/d/PalmLite.app"
        #expect(LoginItem.locationProblem(path: translocated, onReadOnlyVolume: false) != nil)
        #expect(LoginItem.locationProblem(path: "/Applications/PalmLite.app", onReadOnlyVolume: false) == nil)
        #expect(LoginItem.locationProblem(FileManager.default.temporaryDirectory) == nil)
    }
}

@Suite @MainActor struct QRCodeTests {
    @Test func encodesPairingLinks() throws {
        let image = try #require(QRCodeView.image(for: "https://Studio.local:8790/#pair=abcdefghijklmnop"))
        #expect(image.width == image.height)
        #expect(QRCodeView.image(for: "") == nil)
    }
}

@Suite struct CertificateFileTests {
    @Test func writesTheCertificateForSharing() throws {
        let data = Data([0x30, 0x82, 0x01, 0x0A])
        let url = try #require(CertificateFile.writeTemporary(data))
        defer { try? FileManager.default.removeItem(at: url) }
        #expect(url.lastPathComponent == "PalmLite.crt")
        #expect(try Data(contentsOf: url) == data)
        #expect(CertificateFile.writeTemporary(Data()) == nil, "no certificate yet, nothing to share")
    }
}

/// macOS keeps one Accessibility entry per bundle ID, bound to whichever build
/// registered it. A development or test build sharing the installed app's ID
/// takes over that entry, and the installed app then asks for permission
/// although the switch in System Settings is on.
@Suite struct BuildIdentityTests {
    @Test func developmentBuildsNeverShareTheInstalledAppsIdentity() {
        #expect(Bundle.main.bundleIdentifier == "local.palmlite.mac.debug")
    }
}
