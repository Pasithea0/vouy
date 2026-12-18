import SwiftUI

#if os(iOS)
import AVFoundation

struct QRScannerView: View {
    let palette: VouyPalette
    let onScanned: (String) -> Void
    @Environment(\.dismiss) private var dismiss

    @State private var permissionDenied = false
    @State private var cameraUnavailable = false
    @State private var manualCode = ""

    var body: some View {
        ZStack {
            palette.canvas.ignoresSafeArea()

            if !permissionDenied && !cameraUnavailable {
                AVQRScannerRepresentable(
                    onCodeScanned: { code in
                        onScanned(code)
                        dismiss()
                    },
                    onPermissionDenied: {
                        permissionDenied = true
                    },
                    onCameraUnavailable: {
                        cameraUnavailable = true
                    }
                )
                .ignoresSafeArea()

                VStack {
                    HStack {
                        Button {
                            dismiss()
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 16, weight: .semibold))
                                .foregroundStyle(palette.text)
                                .frame(width: 40, height: 40)
                                .background(palette.surface.opacity(0.92), in: Circle())
                        }
                        Spacer()
                    }
                    .padding(.horizontal, 20)
                    .padding(.top, 16)

                    Spacer()

                    RoundedRectangle(cornerRadius: 28, style: .continuous)
                        .fill(Color.white.opacity(0.06))
                        .frame(width: 240, height: 240)
                        .overlay(
                            Image(systemName: "qrcode.viewfinder")
                                .font(.system(size: 44, weight: .light))
                                .foregroundStyle(Color.white.opacity(0.55))
                        )

                    Spacer()

                    Text("Point at the QR code in Vouy Desktop Settings")
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(palette.text)
                        .padding(.horizontal, 18)
                        .padding(.vertical, 12)
                        .background(palette.surface.opacity(0.92), in: Capsule())
                        .padding(.bottom, 32)
                }
            } else {
                fallbackView
            }
        }
    }

    private var fallbackView: some View {
        VStack(spacing: 18) {
            HStack {
                Button {
                    dismiss()
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 16, weight: .semibold))
                        .foregroundStyle(palette.text)
                        .frame(width: 40, height: 40)
                        .background(palette.surface, in: Circle())
                }
                Spacer()
            }

            Spacer()

            Image(systemName: "qrcode")
                .font(.system(size: 42, weight: .light))
                .foregroundStyle(palette.muted)

            Text(permissionDenied ? "Camera access is off" : "Camera unavailable on this device")
                .font(.headline)
                .foregroundStyle(palette.text)

            Text("Paste a vouy://pair?... link or QR JSON payload from your desktop app.")
                .font(.subheadline)
                .foregroundStyle(palette.muted)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 16)

            TextField("vouy://pair?url=...&token=...", text: $manualCode)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .padding(.horizontal, 16)
                .padding(.vertical, 14)
                .background(palette.field, in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))
                .foregroundStyle(palette.text)

            Button {
                let trimmed = manualCode.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !trimmed.isEmpty else { return }
                onScanned(trimmed)
                dismiss()
            } label: {
                Text("Use Pairing Link")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(palette.onAccent)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 14)
                    .background(palette.accent, in: Capsule())
            }

            Spacer()
        }
        .padding(20)
    }
}

private struct AVQRScannerRepresentable: UIViewControllerRepresentable {
    let onCodeScanned: (String) -> Void
    let onPermissionDenied: () -> Void
    let onCameraUnavailable: () -> Void

    func makeUIViewController(context: Context) -> ScannerController {
        let vc = ScannerController()
        vc.onCodeScanned = onCodeScanned
        vc.onPermissionDenied = onPermissionDenied
        vc.onCameraUnavailable = onCameraUnavailable
        return vc
    }

    func updateUIViewController(_ uiViewController: ScannerController, context: Context) {}

    final class ScannerController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
        var onCodeScanned: ((String) -> Void)?
        var onPermissionDenied: (() -> Void)?
        var onCameraUnavailable: (() -> Void)?

        private let session = AVCaptureSession()
        private var previewLayer: AVCaptureVideoPreviewLayer?
        private var didEmit = false

        override func viewDidLoad() {
            super.viewDidLoad()
            checkAndStart()
        }

        override func viewDidLayoutSubviews() {
            super.viewDidLayoutSubviews()
            previewLayer?.frame = view.bounds
        }

        override func viewWillDisappear(_ animated: Bool) {
            super.viewWillDisappear(animated)
            if session.isRunning {
                DispatchQueue.global(qos: .userInitiated).async { [weak session] in
                    session?.stopRunning()
                }
            }
        }

        private func checkAndStart() {
            switch AVCaptureDevice.authorizationStatus(for: .video) {
            case .authorized:
                configureSession()
            case .notDetermined:
                AVCaptureDevice.requestAccess(for: .video) { [weak self] granted in
                    DispatchQueue.main.async {
                        if granted {
                            self?.configureSession()
                        } else {
                            self?.onPermissionDenied?()
                        }
                    }
                }
            default:
                DispatchQueue.main.async { [weak self] in
                    self?.onPermissionDenied?()
                }
            }
        }

        private func configureSession() {
            guard let device = AVCaptureDevice.default(for: .video),
                  let input = try? AVCaptureDeviceInput(device: device) else {
                onCameraUnavailable?()
                return
            }

            let output = AVCaptureMetadataOutput()
            guard session.canAddInput(input), session.canAddOutput(output) else {
                onCameraUnavailable?()
                return
            }

            session.addInput(input)
            session.addOutput(output)
            output.setMetadataObjectsDelegate(self, queue: .main)
            output.metadataObjectTypes = [.qr]

            let layer = AVCaptureVideoPreviewLayer(session: session)
            layer.videoGravity = .resizeAspectFill
            layer.frame = view.bounds
            view.layer.addSublayer(layer)
            previewLayer = layer

            DispatchQueue.global(qos: .userInitiated).async { [weak session] in
                session?.startRunning()
            }
        }

        func metadataOutput(
            _ output: AVCaptureMetadataOutput,
            didOutput metadataObjects: [AVMetadataObject],
            from connection: AVCaptureConnection
        ) {
            guard !didEmit,
                  let readable = metadataObjects.first as? AVMetadataMachineReadableCodeObject,
                  let value = readable.stringValue, !value.isEmpty else {
                return
            }
            didEmit = true
            session.stopRunning()
            onCodeScanned?(value)
        }
    }
}
#else
struct QRScannerView: View {
    let palette: VouyPalette
    let onScanned: (String) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 16) {
            Text("QR Scanner requires iOS camera hardware.")
                .foregroundStyle(palette.text)
            Button("Close") { dismiss() }
        }
        .padding(24)
        .background(palette.canvas)
    }
}
#endif
