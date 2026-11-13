import AppKit
import SwiftUI

struct AboutPane: View {
    static let notice = "PalmLite is a modified version of CmdPalm by Rahat Sagor, licensed under the GNU AGPL v3."

    var body: some View {
        ScrollView {
            VStack(spacing: 0) {
                Image(nsImage: NSApp.applicationIconImage)
                    .resizable()
                    .frame(width: 112, height: 112)
                    .accessibilityHidden(true)
                Text("PalmLite")
                    .font(.largeTitle.weight(.bold))
                    .padding(.top, 8)
                Text(versionText)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                    .padding(.top, 2)
                    .contextMenu {
                        Button("Copy Version") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString("PalmLite \(versionText)", forType: .string)
                        }
                    }
                Text("Your phone as a trackpad, keyboard and media remote for your Mac.")
                    .font(.title3)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 16)

                privacy
                    .frame(maxWidth: 440)
                    .padding(.top, 32)

                Text(Self.notice)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: 440)
                    .padding(.top, 24)
            }
            .padding(.horizontal, 32)
            .padding(.vertical, 24)
            .frame(maxWidth: .infinity)
        }
        .softScrollEdge()
    }

    private var versionText: String {
        "Version \(SystemInfo.appVersion) (\(SystemInfo.buildNumber)) · Core \(coreVersion())"
    }

    private var privacy: some View {
        HStack(alignment: .top, spacing: 12) {
            SymbolBadge(symbol: "lock.fill", color: .blue, size: 28)
            VStack(alignment: .leading, spacing: 4) {
                Text("Private by design")
                    .font(.headline)
                Text("PalmLite works entirely on your local network, and only while Phone control is on. There are no accounts, analytics, cloud services or update checks.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .padding(16)
        .cardBackground(cornerRadius: 12)
    }
}
