import SwiftUI

struct GeneralPane: View {
    @Environment(HostController.self) private var host
    @Environment(Preferences.self) private var preferences
    @Environment(Permissions.self) private var permissions
    @Environment(LoginItem.self) private var loginItem

    var body: some View {
        @Bindable var preferences = preferences
        Form {
            Section {
                DescribedToggle(
                    "Open at login",
                    detail: "Start PalmLite in the menu bar when you log in. Phone control stays off until you turn it on.",
                    isOn: Binding(get: { loginItem.isEnabled }, set: { loginItem.set($0) })
                )
                if loginItem.needsApproval {
                    LabeledContent("PalmLite won’t open at login until you allow it in Login Items.") {
                        Button("Open Login Items") { loginItem.openSettings() }
                    }
                    .font(.caption)
                }
                if let error = loginItem.error {
                    Text(error).font(.caption).foregroundStyle(.red)
                }
            }

            Section("Permissions") {
                PermissionRow(
                    title: "Accessibility",
                    detail: "Lets PalmLite move the pointer, click and type. Required.",
                    granted: permissions.canControl,
                    action: "Open Settings…"
                ) { permissions.requestControl() }
                if !permissions.canControl {
                    Text("If PalmLite is already listed and turned on, select it, remove it with the – button, then add it again. This happens after installing a newly built copy.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Section("Network") {
                Picker(selection: $preferences.linkAddress) {
                    ForEach(Preferences.LinkAddress.allCases) { option in
                        Text(option.label(hostName: SystemInfo.bonjourHostName, addresses: host.pairing?.addresses ?? []))
                            .tag(option)
                    }
                } label: {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Address in the QR codes")
                        Text("The Bonjour name keeps working when the IP address changes. Some Android phones can’t open .local names; choose IP Address for them.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                PortField()
            }
        }
        .settingsForm()
        .onAppear {
            loginItem.refresh()
            permissions.refresh()
            host.refreshPairing()
        }
    }
}

private struct PortField: View {
    @Environment(HostController.self) private var host
    @Environment(Preferences.self) private var preferences
    @State private var text = ""
    @FocusState private var focused: Bool

    var body: some View {
        LabeledContent {
            HStack(spacing: 8) {
                TextField("Port", text: $text, prompt: Text(String(Preferences.defaultPort)))
                    .labelsHidden()
                    .frame(width: 70)
                    .multilineTextAlignment(.trailing)
                    .focused($focused)
                    .onSubmit(apply)
                if parsed != preferences.port {
                    Button("Apply", action: apply).disabled(parsed == nil)
                }
            }
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text("Port")
                Group {
                    if host.preferredPortTaken, let port = host.port {
                        Text("Port \(String(preferences.port)) is in use by another app, so PalmLite is using \(String(port)).")
                    } else if parsed == nil, !text.isEmpty {
                        Text("Use a number from 1024 to 65535.").foregroundStyle(.red)
                    } else {
                        Text("Phones connect on this port. Changing it changes the QR codes, and phones need the new address.")
                    }
                }
                .font(.caption)
                .foregroundStyle(.secondary)
            }
        }
        .onAppear { text = String(preferences.port) }
    }

    private var parsed: Int? {
        Int(text.trimmingCharacters(in: .whitespaces)).flatMap(Preferences.validPort)
    }

    private func apply() {
        guard let port = parsed else { return }
        preferences.port = port
        focused = false
    }
}
