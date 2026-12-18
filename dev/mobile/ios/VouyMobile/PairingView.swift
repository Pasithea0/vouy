import SwiftUI

struct PairingView: View {
    @ObservedObject var store: VouyStore
    let palette: VouyPalette
    @Environment(\.dismiss) private var dismiss

    @State private var selectedMode: ConnectionMode = .local
    @State private var serverURL: String = ""
    @State private var token: String = ""
    @State private var statusMessage: String = ""
    @State private var isTesting: Bool = false
    @State private var showScanner: Bool = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                header

                qrSignInCard

                modePicker

                formFields

                if !statusMessage.isEmpty {
                    Text(statusMessage)
                        .font(.footnote)
                        .foregroundStyle(palette.soft)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(palette.surface, in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))
                }

                actionButtons
            }
            .padding(20)
        }
        .background(palette.canvas.ignoresSafeArea())
        .onAppear {
            selectedMode = store.connection.mode
            serverURL = store.connection.serverURL
            token = store.connection.token
            statusMessage = store.isConnected ? store.serverSummary : ""
        }
        .sheet(isPresented: $showScanner) {
            QRScannerView(palette: palette) { scanned in
                handleScannedPayload(scanned)
            }
        }
    }

    private var header: some View {
        HStack {
            VStack(alignment: .leading, spacing: 4) {
                Text("Connect to Vouy")
                    .font(.title2.weight(.semibold))
                    .foregroundStyle(palette.text)
                Text("Nothing runs on-device. Pair with your desktop or hosted server.")
                    .font(.subheadline)
                    .foregroundStyle(palette.muted)
            }
            Spacer()
            Button {
                dismiss()
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(palette.soft)
                    .frame(width: 34, height: 34)
                    .background(palette.surface, in: Circle())
            }
        }
    }

    private var qrSignInCard: some View {
        Button {
            showScanner = true
        } label: {
            HStack(spacing: 14) {
                Image(systemName: "qrcode.viewfinder")
                    .font(.system(size: 24, weight: .regular))
                    .foregroundStyle(palette.text)
                    .frame(width: 48, height: 48)
                    .background(palette.field, in: RoundedRectangle(cornerRadius: 14, style: .continuous))

                VStack(alignment: .leading, spacing: 3) {
                    Text("QR Code Sign-In")
                        .font(.headline)
                        .foregroundStyle(palette.text)
                    Text("Scan from Vouy Desktop -> Settings -> Remote")
                        .font(.caption)
                        .foregroundStyle(palette.muted)
                }

                Spacer()

                Image(systemName: "chevron.right")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(palette.faint)
            }
            .padding(16)
            .background(palette.surface, in: RoundedRectangle(cornerRadius: VouyRadius.tile, style: .continuous))
        }
        .buttonStyle(.plain)
    }

    private var modePicker: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Connection Mode")
                .font(.caption.weight(.medium))
                .foregroundStyle(palette.muted)

            HStack(spacing: 8) {
                ForEach(ConnectionMode.allCases) { mode in
                    let active = selectedMode == mode
                    Button {
                        selectedMode = mode
                    } label: {
                        Text(mode.title)
                            .font(.subheadline.weight(.medium))
                            .foregroundStyle(active ? palette.onAccent : palette.soft)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 10)
                            .background(active ? palette.accent : palette.surface, in: Capsule())
                    }
                    .buttonStyle(.plain)
                }
            }

            Text(selectedMode.subtitle)
                .font(.caption)
                .foregroundStyle(palette.faint)
        }
    }

    private var formFields: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Server URL")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(palette.muted)

                TextField(selectedMode.placeholderURL, text: $serverURL)
                    #if os(iOS)
                    .keyboardType(.URL)
                    .textInputAutocapitalization(.never)
                    #endif
                    .autocorrectionDisabled()
                    .padding(.horizontal, 16)
                    .padding(.vertical, 14)
                    .background(palette.field, in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))
                    .foregroundStyle(palette.text)
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("Bearer Token or Passkey")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(palette.muted)

                SecureField("Paste token or pairing passkey", text: $token)
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .autocorrectionDisabled()
                    .padding(.horizontal, 16)
                    .padding(.vertical, 14)
                    .background(palette.field, in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))
                    .foregroundStyle(palette.text)
            }
        }
    }

    private var actionButtons: some View {
        VStack(spacing: 10) {
            Button {
                Task { await connectNow() }
            } label: {
                HStack(spacing: 8) {
                    if isTesting {
                        ProgressView()
                            .tint(palette.onAccent)
                    }
                    Text(isTesting ? "Connecting…" : "Save & Connect")
                        .font(.subheadline.weight(.semibold))
                }
                .foregroundStyle(palette.onAccent)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 15)
                .background(palette.accent, in: Capsule())
            }
            .buttonStyle(.plain)
            .disabled(isTesting)

            if store.connection.isConfigured {
                Button {
                    store.disconnect()
                    serverURL = ""
                    token = ""
                    statusMessage = "Disconnected and cleared Keychain credentials."
                } label: {
                    Text("Disconnect")
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(palette.danger)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 13)
                        .background(palette.surface, in: Capsule())
                }
                .buttonStyle(.plain)
            }
        }
    }

    private func handleScannedPayload(_ raw: String) {
        guard let parsed = store.applyQRPayload(raw) else {
            statusMessage = "QR code did not contain a valid vouy://pair URL or JSON payload."
            return
        }
        selectedMode = parsed.mode ?? selectedMode
        serverURL = parsed.url
        token = parsed.token
        Task { await connectNow() }
    }

    private func connectNow() async {
        isTesting = true
        let (ok, message) = await store.saveAndConnect(
            mode: selectedMode,
            url: serverURL,
            tokenOrPasskey: token
        )
        isTesting = false
        statusMessage = message
        if ok {
            token = store.connection.token
            try? await Task.sleep(nanoseconds: 450_000_000)
            dismiss()
        }
    }
}
