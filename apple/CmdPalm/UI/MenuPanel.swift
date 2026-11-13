import SwiftUI

struct MenuBarIcon: View {
    @Environment(HostController.self) private var host
    @Environment(Permissions.self) private var permissions

    var body: some View {
        Image(systemName: symbol)
            .accessibilityLabel(accessibilityLabel)
    }

    private var symbol: String {
        switch host.status {
        case .failed: return "exclamationmark.triangle"
        case .stopped: return "command.square"
        default: break
        }
        if host.paused { return "pause.circle" }
        if !permissions.canControl { return "exclamationmark.triangle" }
        return host.connected.isEmpty ? "command" : "command.circle.fill"
    }

    private var accessibilityLabel: String {
        switch host.status {
        case .failed: return "PalmLite, phone control couldn’t start"
        case .stopped: return "PalmLite, phone control off"
        case .starting: return "PalmLite, starting"
        case .running: break
        }
        if host.paused { return "PalmLite, paused" }
        if !permissions.canControl { return "PalmLite, needs Accessibility permission" }
        return host.connected.isEmpty ? "PalmLite, phone control on" : "PalmLite, connected"
    }
}

struct MenuPanel: View {
    @Environment(HostController.self) private var host
    @Environment(Permissions.self) private var permissions
    @State private var showPairing = false

    var body: some View {
        VStack(spacing: 0) {
            header
                .padding(.horizontal, 16)
                .padding(.top, 14)
                .padding(.bottom, 12)
            Divider()
            VStack(alignment: .leading, spacing: 12) {
                PhoneControlRow()
                alerts
                if host.isOn || isFailed {
                    if !host.connected.isEmpty {
                        devices
                    }
                    if host.connected.isEmpty || showPairing {
                        pairing
                            .transition(.opacity)
                    }
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 12)
            Divider()
            footer
                .padding(6)
        }
        .frame(width: 320)
        .animation(.snappy(duration: 0.2), value: showPairing)
        .animation(.snappy(duration: 0.2), value: host.connected)
        .animation(.snappy(duration: 0.2), value: host.isOn)
        .onAppear {
            if host.isRunning { host.refreshPairing() }
            permissions.refresh()
        }
    }

    private var isFailed: Bool {
        if case .failed = host.status { return true }
        return false
    }

    private var header: some View {
        HStack(spacing: 12) {
            Image(nsImage: NSApp.applicationIconImage)
                .resizable()
                .frame(width: 36, height: 36)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text("PalmLite")
                    .font(.headline)
                HStack(spacing: 6) {
                    StatusDot(color: statusColor, size: 7)
                    Text(statusText)
                        .lineLimit(1)
                }
                .font(.subheadline)
                .foregroundStyle(.secondary)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 8)
        }
    }

    @ViewBuilder
    private var alerts: some View {
        if !permissions.canControl {
            Callout(symbol: "hand.raised.fill", tint: .orange,
                    title: "Allow PalmLite to control this Mac",
                    message: "Turn on PalmLite in Privacy & Security → Accessibility.") {
                Button("Open Settings") { permissions.requestControl() }
            }
        }
        // The Accessibility callout above already covers that notice.
        if let notice = host.notice, permissions.canControl || !notice.contains("Accessibility") {
            Callout(symbol: "info.circle.fill", tint: .secondary, title: notice, message: nil) {
                Button("Dismiss") { host.notice = nil }
            }
        }
        if host.preferredPortTaken, let port = host.port {
            Label("Port \(String(host.preferences.port)) is in use by another app, so PalmLite is using \(String(port)).",
                  systemImage: "info.circle")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 4)
        }
    }

    private var devices: some View {
        VStack(alignment: .leading, spacing: 6) {
            MenuSectionHeader(host.connected.count == 1 ? "Connected Phone" : "Connected Phones") {
                Button {
                    showPairing.toggle()
                } label: {
                    Label(showPairing ? "Hide QR Codes" : "Pair Another", systemImage: showPairing ? "chevron.up" : "plus")
                        .labelStyle(.titleAndIcon)
                }
                .buttonStyle(.borderless)
                .font(.caption.weight(.medium))
                .foregroundStyle(.tint)
            }
            VStack(spacing: 0) {
                ForEach(host.connected, id: \.session) { device in
                    ConnectedDeviceRow(device: device)
                }
            }
            .padding(4)
            .cardBackground()
        }
    }

    private var pairing: some View {
        VStack(alignment: .leading, spacing: 8) {
            MenuSectionHeader(host.connected.isEmpty ? "Connect a Phone" : "Pair Another Phone")
            PairingCard()
        }
    }

    private var footer: some View {
        VStack(spacing: 0) {
            Button {
                SettingsWindowController.show()
            } label: {
                MenuRowLabel(title: "Settings…", symbol: "gearshape", shortcut: "⌘,")
            }
            .keyboardShortcut(",")
            Button {
                NSApp.terminate(nil)
            } label: {
                MenuRowLabel(title: "Quit PalmLite", symbol: "power", shortcut: "⌘Q")
            }
            .keyboardShortcut("q")
        }
        .buttonStyle(MenuRowButtonStyle())
    }

    private var statusText: String {
        switch host.status {
        case .starting: return "Starting…"
        case .stopped: return "Phone control off"
        case .failed: return "Couldn’t start"
        case .running:
            if !host.isOn { return "Turning off…" }
            if host.paused { return host.autoPause.pausedByLock ? "Paused while locked" : "Paused" }
            switch host.connected.count {
            case 0: return "Ready to connect"
            case 1: return "\(host.connected[0].name) connected"
            case let count: return "\(count) phones connected"
            }
        }
    }

    private var statusColor: Color {
        switch host.status {
        case .running: host.paused ? .orange : .green
        case .starting: .yellow
        case .stopped: .gray
        case .failed: .red
        }
    }
}

/// The Phone control switch, with Pause and Resume while it is on.
struct PhoneControlRow: View {
    @Environment(HostController.self) private var host

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Phone control")
                    .font(.callout.weight(.semibold))
                Text(host.isOn ? PhoneControlText.on : PhoneControlText.off)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                if host.isOn, host.isRunning {
                    Button {
                        host.setPaused(!host.paused)
                    } label: {
                        Label(host.paused ? "Resume" : "Pause", systemImage: host.paused ? "play.fill" : "pause.fill")
                    }
                    .controlSize(.small)
                    .padding(.top, 6)
                    .help(host.paused ? "Let connected phones control this Mac again" : "Ignore input from all phones without disconnecting them")
                }
            }
            Spacer(minLength: 8)
            Toggle("Phone control", isOn: Binding(get: { host.isOn }, set: { host.setOn($0) }))
                .toggleStyle(.switch)
                .labelsHidden()
                .accessibilityLabel("Phone control")
        }
        .padding(12)
        .cardBackground()
    }
}

struct Callout<Actions: View>: View {
    let symbol: String
    let tint: Color
    let title: String
    let message: String?
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: symbol)
                .symbolRenderingMode(.hierarchical)
                .font(.system(size: 17))
                .foregroundStyle(tint)
                .frame(width: 20)
            VStack(alignment: .leading, spacing: 4) {
                Text(title)
                    .font(.callout.weight(.semibold))
                    .fixedSize(horizontal: false, vertical: true)
                if let message {
                    Text(message)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                HStack(spacing: 8) { actions() }
                    .controlSize(.small)
                    .padding(.top, 2)
            }
            Spacer(minLength: 0)
        }
        .padding(12)
        .cardBackground(tint: tint)
    }
}
