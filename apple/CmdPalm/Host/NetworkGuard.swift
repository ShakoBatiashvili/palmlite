/// Turns phone control off when the Mac moves to another network, so a
/// server started at home never keeps listening on, say, café Wi-Fi.
///
/// It remembers the Mac's local addresses when the server starts and reports
/// any later difference, including losing every address.
struct NetworkGuard: Equatable {
    static let notice = "Phone control turned off because this Mac’s network changed."

    /// The addresses when the server started, or nil while it is off.
    private(set) var baseline: Set<String>?

    var isArmed: Bool { baseline != nil }

    /// The server started with these addresses.
    mutating func arm(addresses: [String]) {
        baseline = Set(addresses)
    }

    /// The server stopped.
    mutating func disarm() {
        baseline = nil
    }

    /// Whether the server should stop now that the Mac has these addresses.
    /// The order of addresses doesn't matter.
    func shouldStop(currentAddresses addresses: [String]) -> Bool {
        guard let baseline else { return false }
        return Set(addresses) != baseline
    }
}
