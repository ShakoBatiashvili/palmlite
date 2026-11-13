import Foundation
import Observation

/// User settings stored in UserDefaults. Changing one that affects the host
/// calls `onChange` so the controller can push a new configuration.
@MainActor
@Observable
final class Preferences {
    static let defaultPort = 8790

    /// Which address the pairing QR codes use.
    enum LinkAddress: String, CaseIterable, Identifiable {
        case hostName
        case ipAddress
        var id: Self { self }

        var title: String {
            switch self {
            case .hostName: "Bonjour Name"
            case .ipAddress: "IP Address"
            }
        }

        /// The host a phone would open for this choice, such as `Studio.local`
        /// or `192.168.1.5`, or nil when the Mac has none.
        func host(hostName: String, addresses: [String]) -> String? {
            switch self {
            case .hostName:
                var name = hostName.trimmingCharacters(in: .whitespacesAndNewlines)
                while name.hasSuffix(".") { name.removeLast() }
                return name.isEmpty ? nil : name
            case .ipAddress:
                return addresses.first { !$0.isEmpty }
            }
        }

        func label(hostName: String, addresses: [String]) -> String {
            guard let host = host(hostName: hostName, addresses: addresses) else { return title }
            return "\(title) (\(host))"
        }

        var linkHost: LinkHost {
            switch self {
            case .hostName: .hostName
            case .ipAddress: .ipAddress
            }
        }
    }

    enum LogLevel: String, CaseIterable, Identifiable {
        case warn, info, debug, trace
        var id: Self { self }

        var title: String {
            switch self {
            case .warn: "Warnings only"
            case .info: "Normal"
            case .debug: "Detailed"
            case .trace: "Everything"
            }
        }
    }

    private enum Key {
        static let port = "port"
        static let linkAddress = "linkAddress"
        static let logLevel = "logLevel"
        static let onboarded = "onboarded"
    }

    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored var onChange: (() -> Void)?

    var port: Int { didSet { save(port, Key.port) } }
    var linkAddress: LinkAddress { didSet { save(linkAddress.rawValue, Key.linkAddress) } }
    var logLevel: LogLevel { didSet { save(logLevel.rawValue, Key.logLevel, notify: false) } }
    var onboarded: Bool { didSet { save(onboarded, Key.onboarded, notify: false) } }

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        defaults.register(defaults: [
            Key.port: Self.defaultPort,
            Key.linkAddress: LinkAddress.hostName.rawValue,
            Key.logLevel: LogLevel.info.rawValue,
            Key.onboarded: false,
        ])
        port = Self.validPort(defaults.integer(forKey: Key.port)) ?? Self.defaultPort
        linkAddress = LinkAddress(rawValue: defaults.string(forKey: Key.linkAddress) ?? "") ?? .hostName
        logLevel = Self.storedLogLevel(in: defaults)
        onboarded = defaults.bool(forKey: Key.onboarded)
    }

    static func storedLogLevel(in defaults: UserDefaults = .standard) -> LogLevel {
        LogLevel(rawValue: defaults.string(forKey: Key.logLevel) ?? "") ?? .info
    }

    var linkHost: LinkHost { linkAddress.linkHost }

    /// Ports below 1024 need root; 0 would pick a different port every launch.
    static func validPort(_ value: Int) -> Int? {
        (1024...65535).contains(value) ? value : nil
    }

    private func save(_ value: Any, _ key: String, notify: Bool = true) {
        defaults.set(value, forKey: key)
        if notify { onChange?() }
    }
}
