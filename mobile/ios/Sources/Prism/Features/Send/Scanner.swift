import AVFoundation
import PrismShared
import SwiftUI
import UIKit

/// The camera looking for a QR code. The system asks for the camera only when this opens, and
/// without it (or with a no) the address can still be typed.
struct Scanner: View {
    let found: (String) -> Void
    @State private var state = Looking.asking
    @Environment(\.theme) private var theme

    private enum Looking { case asking, on, refused, none }

    var body: some View {
        ZStack {
            theme.palette.sunken.color
            switch state {
            case .asking: ProgressView()
            case .on:
                Camera(found: found)
                RoundedRectangle(cornerRadius: 28, style: .continuous).strokeBorder(.white.opacity(0.9), lineWidth: 3).frame(width: 190, height: 190).accessibilityHidden(true)
            case .refused: EmptyState(t("Prism can't use the camera."), text: t("Allow it in the system's settings, or type the address."), button: (t("Open system settings"), "external", { SendScreen.system() }))
            case .none: EmptyState(t("There is no camera here."), text: t("Type the address of the other device instead."))
            }
        }
        .task {
            guard AVCaptureDevice.default(for: .video) != nil else { return state = .none }
            state = await AVCaptureDevice.requestAccess(for: .video) ? .on : .refused
        }
    }
}

private struct Camera: UIViewRepresentable {
    let found: (String) -> Void

    func makeUIView(context _: Context) -> CameraView {
        let v = CameraView()
        v.found = found
        v.begin()
        return v
    }

    func updateUIView(_ v: CameraView, context _: Context) { v.found = found }
    static func dismantleUIView(_ v: CameraView, coordinator _: ()) { v.end() }
}

private final class CameraView: UIView, @preconcurrency AVCaptureMetadataOutputObjectsDelegate {
    var found: (String) -> Void = { _ in }
    private let session = Session()
    private var turning: NSObjectProtocol?

    /// Starting and stopping takes long, so it has a queue of its own.
    private nonisolated final class Session: @unchecked Sendable {
        let capture = AVCaptureSession()
        let queue = DispatchQueue(label: "prism.camera")
    }

    override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }
    private var preview: AVCaptureVideoPreviewLayer? { layer as? AVCaptureVideoPreviewLayer }

    func begin() {
        guard let camera = AVCaptureDevice.default(for: .video), let input = try? AVCaptureDeviceInput(device: camera) else { return }
        let c = session.capture
        guard c.canAddInput(input) else { return }
        c.addInput(input)
        let codes = AVCaptureMetadataOutput()
        guard c.canAddOutput(codes) else { return }
        c.addOutput(codes)
        codes.setMetadataObjectsDelegate(self, queue: .main)
        codes.metadataObjectTypes = [.qr]
        preview?.session = c
        preview?.videoGravity = .resizeAspectFill
        session.queue.async { [session] in session.capture.startRunning() }
    }

    func end() {
        session.queue.async { [session] in session.capture.stopRunning() }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        // The picture stands still when the phone or iPad is turned.
        let angle: CGFloat = switch window?.windowScene?.interfaceOrientation ?? .portrait {
        case .landscapeRight: 0
        case .landscapeLeft: 180
        case .portraitUpsideDown: 270
        default: 90
        }
        if let c = preview?.connection, c.isVideoRotationAngleSupported(angle) { c.videoRotationAngle = angle }
    }

    func metadataOutput(_: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject], from _: AVCaptureConnection) {
        if let text = objects.compactMap({ ($0 as? AVMetadataMachineReadableCodeObject)?.stringValue }).first { found(text) }
    }
}
