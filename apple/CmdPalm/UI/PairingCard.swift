import SwiftUI

/// The two QR codes a phone needs: the certificate setup page, scanned once
/// per phone, then the one-time pairing link. While phone control is off it
/// explains that and offers to turn it on.
struct PairingCard: View {
    @Environment(HostController.self) private var host
    var qrSize: CGFloat = 116

    var body: some View {
        Group {
            if let pairing = host.pairing, host.isRunning {
                if pairing.addresses.isEmpty {
                    NoNetworkPlaceholder()
                        .padding(.vertical, 16)
                } else {
                    steps(pairing)
                }
            } else {
                ServerStatusPlaceholder()
                    .padding(.vertical, 16)
            }
        }
        .frame(maxWidth: .infinity)
    }

    private func steps(_ pairing: PairingInfo) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            PairingStep(number: 1, title: "Install certificate (once)") {
                QRCodeView(text: pairing.setupLink, size: qrSize, label: "Certificate setup QR code")
            } detail: {
                Text("Scan with the phone’s camera and follow the page to install and trust this Mac’s certificate.")
            }
            .padding(12)
            if !pairing.caFingerprint.isEmpty {
                FingerprintView(fingerprint: pairing.caFingerprint)
                    .padding(.horizontal, 12)
                    .padding(.bottom, 12)
            }
            Divider()
                .padding(.horizontal, 12)
            PairingStep(number: 2, title: "Pair") {
                QRCodeView(text: pairing.link, size: qrSize, label: "Pairing QR code")
            } detail: {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Then scan this code to connect the phone.")
                    HStack(spacing: 4) {
                        Text("Expires in")
                        countdown
                    }
                    .accessibilityElement(children: .combine)
                    Button("New Code") { host.renewPairing() }
                        .controlSize(.small)
                        .help("Make a new pairing code now")
                }
            }
            .padding(12)
        }
        .cardBackground()
    }

    /// A system-driven timer text, which is cheaper than redrawing every second.
    private var countdown: some View {
        let now = Date.now
        let expiry = host.pairingExpiry
        return Text(timerInterval: min(now, expiry)...expiry, countsDown: true, showsHours: false)
            .monospacedDigit()
            .help("The pairing code changes when this reaches zero.")
    }
}

/// A numbered step with its QR code on the left and instructions beside it.
private struct PairingStep<Code: View, Detail: View>: View {
    let number: Int
    let title: String
    @ViewBuilder let code: () -> Code
    @ViewBuilder let detail: () -> Detail

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                StepNumber(number)
                Text(title)
                    .font(.callout.weight(.semibold))
            }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            HStack(alignment: .top, spacing: 12) {
                code()
                detail()
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
        }
    }
}

struct StepNumber: View {
    let number: Int

    init(_ number: Int) {
        self.number = number
    }

    var body: some View {
        Text("\(number)")
            .font(.caption.weight(.bold))
            .foregroundStyle(.white)
            .frame(width: 18, height: 18)
            .background(.tint, in: Circle())
    }
}

/// The certificate fingerprint, to compare with the one the phone shows
/// while installing the certificate.
struct FingerprintView: View {
    let fingerprint: String

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text("Check that the phone shows this SHA-256 fingerprint:")
                .font(.caption)
                .foregroundStyle(.secondary)
            Text(fingerprint)
                .font(.caption2.monospaced())
                .foregroundStyle(.secondary)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Without a network, a QR code would point the phone at itself.
private struct NoNetworkPlaceholder: View {
    var body: some View {
        VStack(spacing: 8) {
            Image(systemName: "wifi.slash")
                .symbolRenderingMode(.hierarchical)
                .font(.title)
                .foregroundStyle(.secondary)
            Text("Not connected to a network")
                .font(.headline)
            Text("Connect this Mac to Wi-Fi or Ethernet, then turn Phone control on again.")
                .font(.caption)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity)
    }
}

struct ServerStatusPlaceholder: View {
    @Environment(HostController.self) private var host

    var body: some View {
        VStack(spacing: 8) {
            switch host.status {
            case .starting:
                ProgressView().controlSize(.small)
                Text("Starting…").foregroundStyle(.secondary)
            case let .failed(message):
                Image(systemName: "exclamationmark.triangle.fill")
                    .symbolRenderingMode(.hierarchical)
                    .font(.title)
                    .foregroundStyle(.orange)
                Text("Phone control couldn’t start")
                    .font(.headline)
                Text(message)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                Button("Try Again") { host.start() }
                    .controlSize(.small)
            case .stopped, .running:
                Image(systemName: "iphone.slash")
                    .symbolRenderingMode(.hierarchical)
                    .font(.title)
                    .foregroundStyle(.secondary)
                Text("Phone control is off")
                    .font(.headline)
                Text(PhoneControlText.off)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                Button("Turn On Phone Control") { host.start() }
                    .controlSize(.small)
            }
        }
        .frame(maxWidth: .infinity)
    }
}

enum PhoneControlText {
    static let off = "Turn it on to pair a phone or let paired phones connect. Nothing listens on the network while it’s off."
    static let on = "Turns off by itself if this Mac’s network changes, and pauses while the screen is locked."
}
