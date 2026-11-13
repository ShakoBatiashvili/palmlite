import AppKit
import SwiftUI
import UniformTypeIdentifiers

struct PhoneSetupPane: View {
    @Environment(HostController.self) private var host

    var body: some View {
        Form {
            Section {
                VStack(alignment: .leading, spacing: 10) {
                    Step(1, "Join the same Wi-Fi network as this Mac and turn on Phone control.")
                    Step(2, "Scan the first code and install this Mac’s certificate. Each phone needs this once.")
                    Step(3, "Scan the second code to pair. Add PalmLite to the Home Screen to use it full screen.")
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.vertical, 4)
                PairingCard(qrSize: 132)
                    .frame(maxWidth: 380)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 8)
            } header: {
                Text("Connect a Phone")
            }

            CertificateSection()
        }
        .settingsForm()
        .onAppear { host.refreshPairing() }
    }
}

private struct Step: View {
    let number: Int
    let text: String

    init(_ number: Int, _ text: String) {
        self.number = number
        self.text = text
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            StepNumber(number)
            Text(text)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// The certificate phones install so they trust PalmLite's encrypted
/// connection, for phones that can't scan the setup code.
private struct CertificateSection: View {
    @Environment(HostController.self) private var host
    @State private var platform = Platform.apple

    enum Platform: String, CaseIterable, Identifiable {
        case apple, android
        var id: Self { self }
    }

    var body: some View {
        Section {
            Text("PalmLite only accepts encrypted connections, so each phone installs this Mac’s certificate once. It was created on this Mac and only covers local network addresses, never websites.")
                .fixedSize(horizontal: false, vertical: true)

            Picker("Phone", selection: $platform) {
                Text("iPhone and iPad").tag(Platform.apple)
                Text("Android").tag(Platform.android)
            }
            .pickerStyle(.segmented)

            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(steps.enumerated()), id: \.offset) { index, step in
                    Step(index + 1, step)
                }
            }
            .padding(.vertical, 4)

            LabeledContent("SHA-256 fingerprint") {
                if host.certificateFingerprint.isEmpty {
                    Text("Turn on Phone control to show the certificate.")
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.trailing)
                } else {
                    Text(host.certificateFingerprint)
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.trailing)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            LabeledContent {
                HStack {
                    ShareButton(title: "Share…", items: shareItems)
                        .help("Send the certificate with AirDrop or another service")
                    Button("Save Certificate…", action: saveCertificate)
                }
                .disabled(host.certificateFingerprint.isEmpty)
            } label: {
                Text("Certificate file")
                Text("AirDrop it to an iPhone, or save it for a phone that can’t scan the code.")
            }
        } header: {
            Text("Certificate")
        }
    }

    private var steps: [String] {
        switch platform {
        case .apple:
            [
                "Scan the first code in the menu bar and download the certificate, or AirDrop it with Share…, and tap Allow.",
                "Open Settings → General → VPN & Device Management, choose the downloaded profile and tap Install.",
                "Open Settings → General → About → Certificate Trust Settings and turn on full trust for it.",
                "Check that the fingerprint shown while installing matches the one below.",
            ]
        case .android:
            [
                "Scan the first code in the menu bar and download the certificate, or copy the saved file to the phone.",
                "Open Settings → Security → More security settings → Encryption & credentials → Install a certificate → CA certificate.",
                "Choose the downloaded PalmLite.crt file.",
            ]
        }
    }

    private func saveCertificate() {
        let data = host.certificate()
        guard !data.isEmpty else { return }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = CertificateFile.name
        panel.allowedContentTypes = [CertificateFile.type]
        AppActivation.shared.present {
            guard panel.runModal() == .OK, let url = panel.url else { return }
            do {
                try data.write(to: url, options: .atomic)
            } catch {
                NSAlert(error: error).runModal()
            }
        }
    }

    private func shareItems() -> [Any] {
        guard let url = CertificateFile.writeTemporary(host.certificate()) else { return [] }
        return [url]
    }
}

enum CertificateFile {
    static let name = "PalmLite.crt"
    static let type = UTType(filenameExtension: "crt") ?? .x509Certificate

    /// Writes the certificate to a private temporary folder for sharing.
    static func writeTemporary(_ data: Data) -> URL? {
        guard !data.isEmpty else { return nil }
        let folder = FileManager.default.temporaryDirectory.appending(path: "PalmLite-share", directoryHint: .isDirectory)
        let url = folder.appending(path: name)
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try data.write(to: url, options: .atomic)
            return url
        } catch {
            return nil
        }
    }
}

/// A button that opens the system share menu, which offers AirDrop, next to itself.
private struct ShareButton: View {
    let title: String
    let items: @MainActor () -> [Any]
    @State private var anchor = ShareAnchor()

    var body: some View {
        Button(title) { anchor.share(items()) }
            .background(ShareAnchorView(anchor: anchor))
    }
}

@MainActor
private final class ShareAnchor {
    weak var view: NSView?

    func share(_ items: [Any]) {
        guard let view, !items.isEmpty else { return }
        NSSharingServicePicker(items: items).show(relativeTo: view.bounds, of: view, preferredEdge: .minY)
    }
}

private struct ShareAnchorView: NSViewRepresentable {
    let anchor: ShareAnchor

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        anchor.view = view
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {
        anchor.view = view
    }
}
