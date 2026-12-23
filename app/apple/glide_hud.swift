import QuartzCore
import AppKit
import ApplicationServices
import AVFoundation
import CoreGraphics
import Foundation

private func blueSweep(_ bounds: CGRect, vertical: Bool = false) -> CAGradientLayer {
    let wave = CAGradientLayer()
    wave.frame = bounds
    wave.startPoint = .zero
    wave.endPoint = CGPoint(x: vertical ? 0 : 1, y: vertical ? 1 : 0)
    wave.colors = [NSColor.systemBlue, .systemCyan, .systemBlue].map { $0.cgColor }
    wave.locations = [0, 0.5, 1]
    if !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
        let drift = CABasicAnimation(keyPath: "locations")
        drift.fromValue = [-0.5, -0.1, 0.5]
        drift.toValue = [0.5, 1.1, 1.5]
        drift.duration = 1.4
        drift.autoreverses = true
        drift.repeatCount = .infinity
        drift.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        wave.add(drift, forKey: "sweep")
    }
    return wave
}

private struct GlideAnnotation {
    let kind: String
    let x: CGFloat
    let y: CGFloat
    let w: CGFloat
    let h: CGFloat
    let text: String
    let expiresAt: TimeInterval
}

private final class GlideAnnotationCanvas: NSView {
    var items: [GlideAnnotation] = []

    func illuminate() {
        wantsLayer = true
        guard let layer else { return }
        layer.sublayers?.forEach { if $0.name == "edge" { $0.removeFromSuperlayer() } }
        let w = bounds.width, h = bounds.height
        for (i, frame) in [CGRect(x:0,y:0,width:w,height:32), CGRect(x:w-32,y:0,width:32,height:h),
                           CGRect(x:0,y:h-32,width:w,height:32), CGRect(x:0,y:0,width:32,height:h)].enumerated() {
            let edge = CAGradientLayer()
            edge.name = "edge"
            edge.frame = frame
            edge.colors = [NSColor.systemBlue.withAlphaComponent(0.96).cgColor,
                           NSColor.cyan.withAlphaComponent(0.36).cgColor, NSColor.clear.cgColor]
            edge.locations = [0, 0.23, 1]
            let start = [CGPoint(x:0.5,y:0), CGPoint(x:1,y:0.5), CGPoint(x:0.5,y:1), CGPoint(x:0,y:0.5)][i]
            edge.startPoint = start
            edge.endPoint = CGPoint(x:1-start.x,y:1-start.y)
            let sweep = blueSweep(frame, vertical: i % 2 == 1)
            sweep.name = "edge"
            edge.frame = sweep.bounds
            sweep.mask = edge
            layer.addSublayer(sweep)
            if !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
                let pulse = CABasicAnimation(keyPath:"opacity")
                pulse.fromValue = 0.72
                pulse.toValue = 1
                pulse.duration = 1.25
                pulse.autoreverses = true
                pulse.repeatCount = .infinity
                pulse.timeOffset = Double(i) * 0.625
                edge.add(pulse, forKey:"wave")
            }
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        let now = Date().timeIntervalSince1970
        items.removeAll { $0.expiresAt < now }
        if items.isEmpty { return }
        let W = bounds.width
        let H = bounds.height

        for item in items {
            let rx = item.x * W
            let ry = H - (item.y * H)
            let rw = max(24.0, item.w * W)
            let rh = max(24.0, item.h * H)
            let rect = NSRect(x: rx - rw * 0.5, y: ry - rh * 0.5, width: rw, height: rh)

            NSColor.systemBlue.withAlphaComponent(0.14).setFill()
            NSColor.systemBlue.withAlphaComponent(0.92).setStroke()

            if item.kind == "circle" {
                let p = NSBezierPath(ovalIn: rect)
                p.lineWidth = 3.0
                p.fill()
                p.stroke()
            } else {
                let p = NSBezierPath(roundedRect: rect, xRadius: 12.0, yRadius: 12.0)
                p.lineWidth = 3.0
                p.fill()
                p.stroke()
            }

            if !item.text.isEmpty {
                let attrs: [NSAttributedString.Key: Any] = [
                    .font: NSFont.systemFont(ofSize: 13, weight: .semibold),
                    .foregroundColor: NSColor.white,
                ]
                let str = NSAttributedString(string: item.text, attributes: attrs)
                let sz = str.size()
                let pill = NSRect(x: rect.midX - (sz.width + 18) * 0.5, y: rect.maxY + 8, width: sz.width + 18, height: sz.height + 8)
                NSColor.black.withAlphaComponent(0.82).setFill()
                NSBezierPath(roundedRect: pill, xRadius: pill.height * 0.5, yRadius: pill.height * 0.5).fill()
                str.draw(at: NSPoint(x: pill.minX + 9, y: pill.minY + 4))
            }
        }
    }
}

/// Vouy's own pointer: a blue arrow with a soft white edge, and a small round
/// badge that grows into a label with what it is doing. Its origin is the tip.
private final class VouyPointer: CALayer {
    private static let blue = NSColor(srgbRed: 0.18, green: 0.48, blue: 1, alpha: 1).cgColor
    private static let pale = NSColor(srgbRed: 0.82, green: 0.91, blue: 1, alpha: 1).cgColor
    private let arrow = CAShapeLayer()
    private let tag = CALayer()
    private let badge = CATextLayer()
    private let badgeBack = CALayer()
    private let words = CATextLayer()
    private let still = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
    private(set) var text = ""

    init(scale: CGFloat) {
        super.init()
        let quiet: [String: CAAction] = ["position": NSNull(), "bounds": NSNull(), "contents": NSNull(), "hidden": NSNull(), "opacity": NSNull(), "sublayers": NSNull()]
        for l in [self, arrow, tag, badge, badgeBack, words] { l.actions = quiet }
        let p = CGMutablePath()
        p.move(to: CGPoint(x: 1, y: -1))
        p.addLine(to: CGPoint(x: 7.2, y: -20.5))
        p.addQuadCurve(to: CGPoint(x: 9.6, y: -20.6), control: CGPoint(x: 8.3, y: -23))
        p.addLine(to: CGPoint(x: 12.6, y: -13.4))
        p.addLine(to: CGPoint(x: 19.9, y: -10.2))
        p.addQuadCurve(to: CGPoint(x: 19.8, y: -7.8), control: CGPoint(x: 22.2, y: -8.9))
        p.closeSubpath()
        arrow.path = p
        arrow.fillColor = Self.blue
        arrow.strokeColor = NSColor.white.cgColor
        arrow.lineWidth = 2.6
        arrow.lineJoin = .round
        arrow.contentsScale = scale
        tag.backgroundColor = Self.blue
        tag.cornerRadius = 12
        badgeBack.backgroundColor = Self.pale
        badgeBack.cornerRadius = 9
        badgeBack.frame = CGRect(x: 3, y: 3, width: 18, height: 18)
        badge.string = "V"
        badge.font = NSFont.systemFont(ofSize: 11, weight: .bold)
        badge.fontSize = 11
        badge.foregroundColor = Self.blue
        badge.alignmentMode = .center
        badge.frame = CGRect(x: 3, y: 4.5, width: 18, height: 14)
        words.font = NSFont.systemFont(ofSize: 12, weight: .semibold)
        words.fontSize = 12
        words.foregroundColor = NSColor.white.cgColor
        words.truncationMode = .end
        badge.contentsScale = scale
        words.contentsScale = scale
        tag.addSublayer(badgeBack)
        tag.addSublayer(badge)
        tag.addSublayer(words)
        addSublayer(tag)
        addSublayer(arrow)
    }

    override init(layer: Any) { super.init(layer: layer) }
    required init?(coder: NSCoder) { nil }

    /// Puts the label on the side where there is room.
    func say(_ next: String, at tip: CGPoint, in area: CGSize) {
        text = next
        var width: CGFloat = 24
        if !next.isEmpty {
            let size = (next as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: 12, weight: .semibold)])
            let w = min(240, ceil(size.width) + 2)
            words.string = next
            words.frame = CGRect(x: 26, y: 4.5, width: w, height: 15)
            width = 26 + w + 9
        }
        words.isHidden = next.isEmpty
        let x: CGFloat = tip.x + 18 + width > area.width ? -width - 4 : 17
        let y: CGFloat = tip.y - 42 < 0 ? 8 : -42
        tag.frame = CGRect(x: x, y: y, width: width, height: 24)
    }

    /// Glides there. Returns how long that takes.
    @discardableResult func go(to tip: CGPoint, jump: Bool) -> TimeInterval {
        let from = presentation()?.position ?? position
        position = tip
        let far = hypot(from.x - tip.x, from.y - tip.y)
        guard !jump, !still, far > 24 else { return 0 }
        let move = CABasicAnimation(keyPath: "position")
        move.fromValue = from
        move.toValue = tip
        move.duration = 0.26
        move.timingFunction = CAMediaTimingFunction(controlPoints: 0.23, 1, 0.32, 1)
        add(move, forKey: "go")
        return move.duration
    }

    func ripple(after delay: TimeInterval) {
        guard !still else { return }
        let ring = CAShapeLayer()
        ring.path = CGPath(ellipseIn: CGRect(x: -18, y: -18, width: 36, height: 36), transform: nil)
        ring.fillColor = Self.blue
        ring.opacity = 0
        insertSublayer(ring, at: 0)
        let grow = CABasicAnimation(keyPath: "transform.scale")
        grow.fromValue = 0.35
        grow.toValue = 1
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = 0.4
        fade.toValue = 0
        let both = CAAnimationGroup()
        both.animations = [grow, fade]
        both.duration = 0.28
        both.beginTime = CACurrentMediaTime() + delay
        ring.add(both, forKey: "ripple")
        DispatchQueue.main.asyncAfter(deadline: .now() + delay + 0.4) { ring.removeFromSuperlayer() }
    }
}

private final class GlideAnnotationOverlay {
    static let shared = GlideAnnotationOverlay()
    private var window: NSWindow?
    private var canvas: GlideAnnotationCanvas?
    private var clearTimer: Timer?

    private func ensureWindow() {
        if window != nil { return }
        guard let screen = NSScreen.screens.first else { return }
        let w = NSWindow(contentRect: screen.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        w.isOpaque = false
        w.backgroundColor = .clear
        w.ignoresMouseEvents = true
        w.sharingType = .none
        w.level = .screenSaver
        w.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        let c = GlideAnnotationCanvas(frame: NSRect(origin: .zero, size: screen.frame.size))
        w.contentView = c
        window = w
        canvas = c
    }

    private var pointer: VouyPointer?

    /// Shows the window over the whole main screen. Main thread only.
    private func raise() -> GlideAnnotationCanvas? {
        ensureWindow()
        guard let win = window, let c = canvas else { return nil }
        if let screen = NSScreen.screens.first {
            win.setFrame(screen.frame, display: false)
            c.frame = NSRect(origin: .zero, size: screen.frame.size)
        }
        if !win.isVisible { c.illuminate() }
        GlideHUDController.shared.showActivity()
        win.orderFrontRegardless()
        clearTimer?.invalidate()
        clearTimer = Timer.scheduledTimer(withTimeInterval: 8, repeats: false) { [weak self] _ in self?.lower() }
        return c
    }

    private func lower() {
        clearTimer?.invalidate()
        canvas?.items.removeAll()
        canvas?.needsDisplay = true
        canvas?.layer?.sublayers?.filter { $0.name == "edge" }.forEach { $0.removeFromSuperlayer() }
        pointer?.removeFromSuperlayer()
        pointer = nil
        window?.orderOut(nil)
        GlideHUDController.shared.endActivity()
    }

    /// Moves Vouy's pointer. Without a place it stays, or starts at the mouse.
    func point(x: CGFloat?, y: CGFloat?, label: String?, click: Bool = false, jump: Bool = false) {
        DispatchQueue.main.async {
            guard let c = self.raise(), let root = c.layer, let win = self.window else { return }
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            let p: VouyPointer
            if let old = self.pointer {
                p = old
            } else {
                p = VouyPointer(scale: win.backingScaleFactor)
                let mouse = win.convertPoint(fromScreen: NSEvent.mouseLocation)
                p.position = CGPoint(x: min(max(mouse.x, 0), c.bounds.width), y: min(max(mouse.y, 0), c.bounds.height))
                p.zPosition = 10
                root.addSublayer(p)
                self.pointer = p
            }
            var tip = p.position
            if let x, let y { tip = CGPoint(x: x * c.bounds.width, y: (1 - y) * c.bounds.height) }
            p.say(label ?? p.text, at: tip, in: c.bounds.size)
            let wait = p.go(to: tip, jump: jump)
            if click { p.ripple(after: wait) }
            CATransaction.commit()
        }
    }

    func add(kind: String, x: CGFloat, y: CGFloat, w: CGFloat, h: CGFloat, text: String) {
        DispatchQueue.main.async {
            guard let c = self.raise() else { return }
            c.items.removeAll { $0.text.isEmpty }
            c.items.append(GlideAnnotation(kind: kind, x: x, y: y, w: w, h: h, text: text, expiresAt: Date().timeIntervalSince1970 + 5))
            c.needsDisplay = true
            DispatchQueue.main.asyncAfter(deadline: .now() + 5.1) { c.needsDisplay = true }
        }
    }

    /// Takes the overlay off the screen while a picture is taken, so the model
    /// never sees it. Returns once it is gone.
    func setCapturing(_ on: Bool) {
        let work = {
            guard let win = self.window else { return }
            win.alphaValue = on ? 0 : 1
            win.displayIfNeeded()
            CATransaction.flush()
        }
        if Thread.isMainThread { return work() }
        let done = DispatchSemaphore(value: 0)
        DispatchQueue.main.async { work(); done.signal() }
        _ = done.wait(timeout: .now() + 0.5)
    }

    func clear() {
        DispatchQueue.main.async { self.lower() }
    }
}

private final class GlideHUDPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

private final class GlideHUDController: NSObject, NSTextFieldDelegate {
    static let shared = GlideHUDController()
    private let lock = NSLock()
    private var events: [String] = []
    private var panel: GlideHUDPanel?
    private var mic: NSButton?
    private var compact = false
    private var running = false
    private var activity: CAGradientLayer?
    private var menuButton: NSButton?
    private var labels = [String:String]()
    private var models = [String]()
    private var selectedModel = ""
    private var dictating = false
    private var glassContent: NSView?

    private func label(_ key: String) -> String { labels[key] ?? key }

    @objc private func toggleDictation() {
        dictating.toggle()
        inputField?.isEditable = !dictating
        if dictating { panel?.makeFirstResponder(nil) }
        if !dictating { inputField?.stringValue = "" }
        pushEvent(["type": "dictation", "enabled": dictating])
    }

    @objc private func copyText() {
        let text = inputField?.stringValue ?? ""
        guard !text.isEmpty else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    @objc private func chooseModel(_ sender: NSMenuItem) {
        selectedModel = sender.title
        pushEvent(["type": "model", "model": selectedModel])
    }

    func makeMenu() -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        func item(_ name: String, _ symbol: String, _ action: Selector?) -> NSMenuItem {
            let entry = NSMenuItem(title: label(name), action: action, keyEquivalent: "")
            entry.target = self
            entry.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
            menu.addItem(entry)
            return entry
        }
        let model = item("Model", "cpu", nil)
        let choices = NSMenu()
        for name in models {
            let option = NSMenuItem(title: name, action: #selector(chooseModel(_:)), keyEquivalent: "")
            option.target = self
            option.state = name == selectedModel ? .on : .off
            choices.addItem(option)
        }
        model.submenu = choices
        menu.addItem(.separator())
        item("Dictation", "text.cursor", #selector(toggleDictation)).state = dictating ? .on : .off
        item("Copy", "doc.on.doc", #selector(copyText)).isEnabled = !(inputField?.stringValue.isEmpty ?? true)
        menu.addItem(.separator())
        _ = item(compact ? "Expand" : "Collapse", compact ? "arrow.up.left.and.arrow.down.right" : "arrow.down.right.and.arrow.up.left", #selector(toggleSize))
        return menu
    }

    @objc private func showMenu() {
        guard let button = menuButton else { return }
        makeMenu().popUp(positioning: nil, at: NSPoint(x: 0, y: button.bounds.maxY + 6), in: button)
    }
    private var lastFlags: Int32 = -1

    func showActivity() {
        guard activity == nil, let view = glassContent, panel?.isVisible == true else { return }
        let wave = blueSweep(view.bounds)
        wave.opacity = 0.32
        let mask = CAShapeLayer()
        func crest(_ rise: CGFloat) -> CGPath {
            let path = CGMutablePath()
            let w = view.bounds.width
            path.move(to: .zero)
            path.addLine(to: CGPoint(x: 0, y: 24))
            path.addCurve(to: CGPoint(x: w, y: 24), control1: CGPoint(x: w * 0.34, y: 24 + rise), control2: CGPoint(x: w * 0.66, y: 24 - rise))
            path.addLine(to: CGPoint(x: w, y: 0))
            path.closeSubpath()
            return path
        }
        mask.path = crest(30)
        if !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
            let swing = CABasicAnimation(keyPath: "path")
            swing.fromValue = crest(48)
            swing.toValue = crest(-48)
            swing.duration = 1.1
            swing.autoreverses = true
            swing.repeatCount = .infinity
            swing.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
            mask.add(swing, forKey: "crest")
        }
        wave.mask = mask
        wave.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
        view.layer?.insertSublayer(wave, at: 0)
        activity = wave
    }

    func endActivity() {
        activity?.removeFromSuperlayer()
        activity = nil
    }

    @objc private func toggleSize() {
        guard let panel else { return }
        compact.toggle()
        let width: CGFloat = compact ? 138 : 510
        var frame = panel.frame
        frame.origin.x = frame.midX - width / 2
        frame.size.width = width
        if let visible = panel.screen?.visibleFrame {
            frame.origin.x = max(visible.minX, min(frame.minX, visible.maxX - width))
        }
        inputField?.isHidden = compact
        menuButton?.setFrameOrigin(NSPoint(x: width - 68, y: 9))
        screenBtn?.setFrameOrigin(NSPoint(x: width - 98, y: 9))
        stopBtn?.setFrameOrigin(NSPoint(x: width - 36, y: 9))
        let active = activity != nil
        endActivity()
        panel.setFrame(frame, display: true, animate: !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
        if active { showActivity() }
    }
    private var inputField: NSTextField?

    private var screenBtn: NSButton?
    private var stopBtn: NSButton?
    private var globalEscMonitor: Any?
    private var lastEscTime: TimeInterval = 0
    private var lastTranscript: String = ""
    private var isOpen: Bool = false

    private func pushEvent(_ dict: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: dict),
              let s = String(data: data, encoding: .utf8) else { return }
        lock.lock()
        events.append(s)
        lock.unlock()
    }

    func popEvent() -> String? {
        lock.lock()
        defer { lock.unlock() }
        if events.isEmpty { return nil }
        return events.removeFirst()
    }

    func openState() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return isOpen
    }

    private func buildPanel() {
        if panel != nil { return }
        let width: CGFloat = 510
        let height: CGFloat = 46
        let screenFrame = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let origin = NSPoint(x: screenFrame.midX - width * 0.5, y: screenFrame.minY + 34)

        let p = GlideHUDPanel(
            contentRect: NSRect(origin: origin, size: NSSize(width: width, height: height)),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.level = .floating
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        p.isMovableByWindowBackground = true

        let container = NSView(frame: NSRect(x: 0, y: 0, width: width, height: height))
        container.wantsLayer = true
        container.layer?.cornerRadius = height * 0.5
        container.layer?.masksToBounds = true

        let content = NSView(frame: container.bounds)
        content.autoresizingMask = [.width, .height]
        content.wantsLayer = true
        glassContent = content
        if #available(macOS 26.0, *) {
            let glass = NSGlassEffectView(frame: container.bounds)
            glass.style = .clear
            glass.cornerRadius = height / 2
            glass.autoresizingMask = [.width, .height]
            glass.contentView = content
            container.addSubview(glass)
        } else {
            let effect = NSVisualEffectView(frame: container.bounds)
            effect.material = .hudWindow
            effect.blendingMode = .behindWindow
            effect.state = .active
            effect.autoresizingMask = [.width, .height]
            effect.addSubview(content)
            container.addSubview(effect)
        }
        func control(_ x: CGFloat, _ symbol: String, _ title: String, _ action: Selector) -> NSButton {
            let button = NSButton(frame: NSRect(x: x, y: 9, width: 28, height: 28))
            button.title = ""
            button.isBordered = false
            button.imagePosition = .imageOnly
            button.image = NSImage(systemSymbolName: symbol, accessibilityDescription: title)
            button.symbolConfiguration = .init(pointSize: 14, weight: .medium)
            button.target = self
            button.action = action
            button.toolTip = title
            content.addSubview(button)
            return button
        }
        mic = control(10, "waveform", "Voice", #selector(onToggleVoice))
        screenBtn = control(width - 98, "display", "Screen", #selector(onToggleScreen))
        menuButton = control(width - 68, "ellipsis", "More", #selector(showMenu))
        stopBtn = control(width - 36, "xmark", "Close", #selector(onCloseOrStop))

        let field = NSTextField(frame: NSRect(x: 46, y: 13, width: width - 150, height: 20))
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.font = NSFont.systemFont(ofSize: 13.5, weight: .medium)
        field.placeholderString = "Glide"
        field.delegate = self
        field.target = self
        field.action = #selector(onSubmitText)
        content.addSubview(field)
        p.contentView = container
        panel = p
        inputField = field
    }

    func show(modelsJson: String, selected: String) {
        lock.lock()
        isOpen = true
        lock.unlock()
        DispatchQueue.main.async {
            self.buildPanel()
            self.updateModels(modelsJson: modelsJson, selected: selected)
            self.panel?.orderFrontRegardless()
            self.lastFlags = -1
            if self.globalEscMonitor == nil {
                self.globalEscMonitor = NSEvent.addGlobalMonitorForEvents(matching: .keyDown) { ev in
                    guard ev.keyCode == 53 else { return }
                    let now = Date().timeIntervalSince1970
                    if now - self.lastEscTime < 0.48 {
                        self.lastEscTime = 0
                        GlideAnnotationOverlay.shared.clear()
                        self.pushEvent(["type": "stop"])
                    } else {
                        self.lastEscTime = now
                    }
                }
            }
        }
    }

    func hide() {
        lock.lock()
        isOpen = false
        lock.unlock()
        DispatchQueue.main.async {
            self.endActivity()
            self.panel?.orderOut(nil)
            GlideAnnotationOverlay.shared.clear()
            if let m = self.globalEscMonitor {
                NSEvent.removeMonitor(m)
                self.globalEscMonitor = nil
            }
        }
    }

    func updateModels(modelsJson: String, selected: String) {
        guard let data = modelsJson.data(using: .utf8),
              let info = try? JSONSerialization.jsonObject(with: data) as? [String:Any] else { return }
        models = info["models"] as? [String] ?? []
        labels = info["labels"] as? [String:String] ?? [:]
        selectedModel = selected
        dictating = false
        inputField?.isEditable = true
        screenBtn?.toolTip = label("Screen")
        menuButton?.toolTip = label("More")
    }

    func setState(status: String, transcript: String, flags: Int32, level: Float) {
        DispatchQueue.main.async {
            let listening = (flags & 1) != 0
            let busy = (flags & 2) != 0
            let speaking = (flags & 4) != 0
            let watching = (flags & 8) != 0

            self.running = busy || speaking
            if self.lastFlags != flags {
                self.mic?.image = NSImage(systemSymbolName: listening ? "waveform" : "pause.circle", accessibilityDescription: self.label(listening ? "Pause" : "Resume"))
            }

            if self.dictating && !transcript.isEmpty {
                self.inputField?.stringValue = transcript
            } else if self.inputField?.currentEditor() == nil {
                if !transcript.isEmpty && transcript != self.lastTranscript {
                    self.inputField?.stringValue = transcript
                } else if transcript.isEmpty && !self.lastTranscript.isEmpty && self.inputField?.stringValue == self.lastTranscript {
                    self.inputField?.stringValue = ""
                }
                if !status.isEmpty && self.inputField?.placeholderString != status {
                    self.inputField?.placeholderString = status
                }
            }
            self.lastTranscript = transcript
            guard self.lastFlags != flags else { return }
            self.lastFlags = flags
            self.mic?.toolTip = self.label(listening ? "Pause" : "Resume")
            self.mic?.contentTintColor = listening ? .labelColor : .secondaryLabelColor
            self.screenBtn?.contentTintColor = watching ? .systemBlue : .labelColor
            self.stopBtn?.toolTip = self.label(self.running ? "Stop" : "Close")
            self.stopBtn?.image = NSImage(
                systemSymbolName: (busy || speaking) ? "stop.fill" : "xmark",
                accessibilityDescription: "Stop"
            )
            self.stopBtn?.contentTintColor = (busy || speaking) ? NSColor.systemRed : NSColor.secondaryLabelColor
        }
    }

    @objc private func onToggleVoice() {
        pushEvent(["type": "toggle_voice"])
    }

    @objc private func onToggleScreen() {
        pushEvent(["type": "toggle_screen"])
    }

    @objc private func onCloseOrStop() {
        if running {
            pushEvent(["type": "stop"])
        } else {
            hide()
            pushEvent(["type": "close"])
        }
    }

    @objc private func onSubmitText() {
        guard let field = inputField, lastFlags & 2 == 0 else { return }
        let text = field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.isEmpty { return }
        if dictating { copyText(); return }
        field.stringValue = ""
        pushEvent(["type": "submit", "text": text])
    }
}

private func keyCodeForName(_ name: String) -> CGKeyCode? {
    switch name.lowercased() {
    case "a": return 0
    case "s": return 1
    case "d": return 2
    case "f": return 3
    case "h": return 4
    case "g": return 5
    case "z": return 6
    case "x": return 7
    case "c": return 8
    case "v": return 9
    case "b": return 11
    case "q": return 12
    case "w": return 13
    case "e": return 14
    case "r": return 15
    case "y": return 16
    case "t": return 17
    case "1": return 18
    case "2": return 19
    case "3": return 20
    case "4": return 21
    case "6": return 22
    case "5": return 23
    case "9": return 25
    case "7": return 26
    case "8": return 28
    case "0": return 29
    case "o": return 31
    case "u": return 32
    case "i": return 34
    case "p": return 35
    case "return", "enter": return 36
    case "l": return 37
    case "j": return 38
    case "k": return 40
    case "n": return 45
    case "m": return 46
    case "tab": return 48
    case "space": return 49
    case "delete", "backspace": return 51
    case "escape", "esc": return 53
    case "left": return 123
    case "right": return 124
    case "down": return 125
    case "up": return 126
    default: return nil
    }
}

/// A place as parts of the screen. Values over 1 are points, as `read_ui` gives them.
private func screenShare(_ x: Double, _ y: Double) -> (CGFloat, CGFloat) {
    let size = CGDisplayBounds(CGMainDisplayID()).size
    let points = x > 1 || y > 1
    let sx = points ? CGFloat(x) / max(1, size.width) : CGFloat(x)
    let sy = points ? CGFloat(y) / max(1, size.height) : CGFloat(y)
    return (max(0, min(1, sx)), max(0, min(1, sy)))
}

/// The name of the control at a point on the screen, for the label of the pointer.
private func controlName(at pt: CGPoint) -> String? {
    guard AXIsProcessTrusted() else { return nil }
    let all = AXUIElementCreateSystemWide()
    AXUIElementSetMessagingTimeout(all, 0.12)
    var found: AXUIElement?
    guard AXUIElementCopyElementAtPosition(all, Float(pt.x), Float(pt.y), &found) == .success, let el = found else { return nil }
    AXUIElementSetMessagingTimeout(el, 0.12)
    func read(_ key: String) -> String? {
        var ref: CFTypeRef?
        guard AXUIElementCopyAttributeValue(el, key as CFString, &ref) == .success, let s = ref as? String else { return nil }
        let line = s.split(whereSeparator: \.isNewline).first.map(String.init)?.trimmingCharacters(in: .whitespaces) ?? ""
        return line.isEmpty ? nil : line
    }
    // Only controls. The text of a field could be private.
    guard let role = read(kAXRoleAttribute), ["AXButton", "AXLink", "AXCheckBox", "AXRadioButton", "AXPopUpButton", "AXMenuButton", "AXMenuItem", "AXMenuBarItem", "AXTab"].contains(role) else { return nil }
    return (read(kAXTitleAttribute) ?? read(kAXDescriptionAttribute)).map { $0.count > 26 ? $0.prefix(25) + "…" : $0 }
}

private func screenPoint(_ rx: Double, _ ry: Double) -> CGPoint {
    let (nx, ny) = screenShare(rx, ry)
    let bounds = CGDisplayBounds(CGMainDisplayID())
    let x = bounds.origin.x + bounds.size.width * nx
    let y = bounds.origin.y + bounds.size.height * ny
    return CGPoint(x: x, y: y)
}

private func execDesktopAction(_ dict: [String: Any]) -> Bool {
    guard let op = dict["op"] as? String else { return false }
    let src = CGEventSource(stateID: .hidSystemState)
    let label = dict["label"] as? String

    switch op {
    case "open_app":
        guard let appName = dict["app"] as? String, !appName.isEmpty else { return false }
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/open")
        proc.arguments = ["-a", appName]
        do { try proc.run(); return true } catch { return false }

    case "open_url":
        guard let urlStr = dict["url"] as? String, let url = URL(string: urlStr) else { return false }
        return NSWorkspace.shared.open(url)

    case "move":
        let (sx, sy) = screenShare(dict["x"] as? Double ?? 0.5, dict["y"] as? Double ?? 0.5)
        GlideAnnotationOverlay.shared.point(x: sx, y: sy, label: label)
        let pt = screenPoint(dict["x"] as? Double ?? 0.5, dict["y"] as? Double ?? 0.5)
        CGEvent(mouseEventSource: src, mouseType: .mouseMoved, mouseCursorPosition: pt, mouseButton: .left)?.post(tap: .cghidEventTap)
        return true

    case "click", "double_click", "right_click", "middle_click":
        let pt = screenPoint(dict["x"] as? Double ?? 0.5, dict["y"] as? Double ?? 0.5)
        let (sx, sy) = screenShare(dict["x"] as? Double ?? 0.5, dict["y"] as? Double ?? 0.5)
        var says = label
        if let named = dict["label_named"] as? String, let name = controlName(at: pt) { says = named.replacingOccurrences(of: "{what}", with: name) }
        GlideAnnotationOverlay.shared.point(x: sx, y: sy, label: says, click: true)
        // Let the pointer arrive before the click happens.
        if !Thread.isMainThread { usleep(240_000) }
        let isRight = op == "right_click"
        let middle = op == "middle_click"
        let downType: CGEventType = middle ? .otherMouseDown : isRight ? .rightMouseDown : .leftMouseDown
        let upType: CGEventType = middle ? .otherMouseUp : isRight ? .rightMouseUp : .leftMouseUp
        let btn: CGMouseButton = middle ? .center : isRight ? .right : .left
        let clicks = op == "double_click" ? 2 : 1
        for c in 1...clicks {
            if let down = CGEvent(mouseEventSource: src, mouseType: downType, mouseCursorPosition: pt, mouseButton: btn) {
                down.setIntegerValueField(.mouseEventClickState, value: Int64(c))
                down.post(tap: .cghidEventTap)
            }
            if let up = CGEvent(mouseEventSource: src, mouseType: upType, mouseCursorPosition: pt, mouseButton: btn) {
                up.setIntegerValueField(.mouseEventClickState, value: Int64(c))
                up.post(tap: .cghidEventTap)
            }
        }
        return true

    case "drag":
        guard let x = (dict["x1"] ?? dict["x"]) as? Double, let y = (dict["y1"] ?? dict["y"]) as? Double,
              let tx = (dict["x2"] ?? dict["to_x"]) as? Double, let ty = (dict["y2"] ?? dict["to_y"]) as? Double else { return false }
        let p1 = screenPoint(x, y)
        let p2 = screenPoint(tx, ty)
        let (a, z) = (screenShare(x, y), screenShare(tx, ty))
        GlideAnnotationOverlay.shared.point(x: a.0, y: a.1, label: label)
        if !Thread.isMainThread { usleep(240_000) }
        CGEvent(mouseEventSource: src, mouseType: .leftMouseDown, mouseCursorPosition: p1, mouseButton: .left)?.post(tap: .cghidEventTap)
        let steps = 10
        for i in 1...steps {
            let t = CGFloat(i) / CGFloat(steps)
            let pt = CGPoint(x: p1.x + (p2.x - p1.x) * t, y: p1.y + (p2.y - p1.y) * t)
            CGEvent(mouseEventSource: src, mouseType: .leftMouseDragged, mouseCursorPosition: pt, mouseButton: .left)?.post(tap: .cghidEventTap)
            GlideAnnotationOverlay.shared.point(x: a.0 + (z.0 - a.0) * t, y: a.1 + (z.1 - a.1) * t, label: label, jump: true)
            usleep(8000)
        }
        CGEvent(mouseEventSource: src, mouseType: .leftMouseUp, mouseCursorPosition: p2, mouseButton: .left)?.post(tap: .cghidEventTap)
        return true

    case "scroll":
        let dy = Int32(clamping: dict["dy"] as? Int ?? -240)
        let dx = Int32(clamping: dict["dx"] as? Int ?? 0)
        CGEvent(scrollWheelEvent2Source: src, units: .pixel, wheelCount: 2, wheel1: dy, wheel2: dx, wheel3: 0)?.post(tap: .cghidEventTap)
        return true

    case "type":
        guard let text = dict["text"] as? String, !text.isEmpty else { return false }
        for scalar in text.unicodeScalars {
            let units = Array(String(scalar).utf16)
            if let down = CGEvent(keyboardEventSource: src, virtualKey: 0, keyDown: true) {
                down.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                down.post(tap: .cghidEventTap)
            }
            if let up = CGEvent(keyboardEventSource: src, virtualKey: 0, keyDown: false) {
                up.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                up.post(tap: .cghidEventTap)
            }
        }
        return true

    case "key":
        guard let combo = dict["combo"] as? String, !combo.isEmpty else { return false }
        let parts = combo.lowercased().split(separator: "+").map(String.init)
        var flags: CGEventFlags = []
        var keyName = ""
        for p in parts {
            switch p {
            case "cmd", "command", "meta": flags.insert(.maskCommand)
            case "shift": flags.insert(.maskShift)
            case "alt", "opt", "option": flags.insert(.maskAlternate)
            case "ctrl", "control": flags.insert(.maskControl)
            default: keyName = p
            }
        }
        guard let code = keyCodeForName(keyName) else { return false }
        if let down = CGEvent(keyboardEventSource: src, virtualKey: code, keyDown: true) {
            down.flags = flags
            down.post(tap: .cghidEventTap)
        }
        if let up = CGEvent(keyboardEventSource: src, virtualKey: code, keyDown: false) {
            up.flags = flags
            up.post(tap: .cghidEventTap)
        }
        return true

    case "annotate":
        let kind = (dict["kind"] as? String) ?? "box"
        let x = CGFloat(dict["x"] as? Double ?? 0.5)
        let y = CGFloat(dict["y"] as? Double ?? 0.5)
        let w = CGFloat(dict["w"] as? Double ?? 0.14)
        let h = CGFloat(dict["h"] as? Double ?? 0.08)
        let text = (dict["text"] as? String) ?? ""
        GlideAnnotationOverlay.shared.add(kind: kind, x: x, y: y, w: w, h: h, text: text)
        return true

    default:
        return false
    }
}

private func collectAXElements(_ root: AXUIElement, screenBounds: CGRect, depth: Int, out: inout [[String: Any]]) {
    if depth > 4 || out.count >= 24 { return }
    var roleRef: CFTypeRef?
    AXUIElementCopyAttributeValue(root, kAXRoleAttribute as CFString, &roleRef)
    let role = (roleRef as? String) ?? ""

    if ["AXButton", "AXTextField", "AXTextArea", "AXLink", "AXCheckBox", "AXPopUpButton", "AXTabGroup"].contains(role) {
        var titleRef: CFTypeRef?
        AXUIElementCopyAttributeValue(root, kAXTitleAttribute as CFString, &titleRef)
        var descRef: CFTypeRef?
        AXUIElementCopyAttributeValue(root, kAXDescriptionAttribute as CFString, &descRef)
        let label = ((titleRef as? String)?.isEmpty == false ? (titleRef as? String) : (descRef as? String)) ?? ""

        var posRef: CFTypeRef?
        var sizeRef: CFTypeRef?
        AXUIElementCopyAttributeValue(root, kAXPositionAttribute as CFString, &posRef)
        AXUIElementCopyAttributeValue(root, kAXSizeAttribute as CFString, &sizeRef)
        if !label.isEmpty, let pVal = posRef, let sVal = sizeRef,
           CFGetTypeID(pVal) == AXValueGetTypeID(), CFGetTypeID(sVal) == AXValueGetTypeID() {
            var pt = CGPoint.zero
            var sz = CGSize.zero
            AXValueGetValue(pVal as! AXValue, .cgPoint, &pt)
            AXValueGetValue(sVal as! AXValue, .cgSize, &sz)
            if sz.width > 4 && sz.height > 4 && screenBounds.width > 0 && screenBounds.height > 0 {
                let cx = Double((pt.x + sz.width * 0.5 - screenBounds.origin.x) / screenBounds.width)
                let cy = Double((pt.y + sz.height * 0.5 - screenBounds.origin.y) / screenBounds.height)
                if cx >= 0 && cx <= 1 && cy >= 0 && cy <= 1 {
                    out.append([
                        "role": role.replacingOccurrences(of: "AX", with: ""),
                        "label": String(label.prefix(48)),
                        "x": (cx * 1000).rounded() / 1000,
                        "y": (cy * 1000).rounded() / 1000,
                    ])
                }
            }
        }
    }

    var childrenRef: CFTypeRef?
    if AXUIElementCopyAttributeValue(root, kAXChildrenAttribute as CFString, &childrenRef) == .success,
       let children = childrenRef as? [AXUIElement] {
        for child in children.prefix(18) {
            if out.count >= 24 { break }
            collectAXElements(child, screenBounds: screenBounds, depth: depth + 1, out: &out)
        }
    }
}

@_cdecl("vouy_glide_hud_show")
public func vouyGlideHudShow(_ modelsJson: UnsafePointer<CChar>?, _ selected: UnsafePointer<CChar>?) {
    let m = modelsJson.map { String(cString: $0) } ?? "[]"
    let s = selected.map { String(cString: $0) } ?? ""
    GlideHUDController.shared.show(modelsJson: m, selected: s)
}

@_cdecl("vouy_glide_hud_hide")
public func vouyGlideHudHide() {
    GlideHUDController.shared.hide()
}

@_cdecl("vouy_glide_hud_is_open")
public func vouyGlideHudIsOpen() -> Int32 {
    return GlideHUDController.shared.openState() ? 1 : 0
}

@_cdecl("vouy_glide_hud_set_state")
public func vouyGlideHudSetState(_ status: UnsafePointer<CChar>?, _ transcript: UnsafePointer<CChar>?, _ flags: Int32, _ level: Float) {
    let st = status.map { String(cString: $0) } ?? ""
    let tr = transcript.map { String(cString: $0) } ?? ""
    GlideHUDController.shared.setState(status: st, transcript: tr, flags: flags, level: level)
}

@_cdecl("vouy_glide_hud_poll_event")
public func vouyGlideHudPollEvent(_ buf: UnsafeMutablePointer<CChar>?, _ cap: Int) -> Int {
    guard let ev = GlideHUDController.shared.popEvent(), let buf = buf, cap > 1 else { return 0 }
    let utf8 = Array(ev.utf8)
    let n = min(utf8.count, cap - 1)
    if n > 0 {
        _ = utf8.withUnsafeBytes { ptr in memcpy(buf, ptr.baseAddress!, n) }
    }
    buf[n] = 0
    return n
}

@_cdecl("vouy_glide_exec_action")
public func vouyGlideExecAction(_ jsonPtr: UnsafePointer<CChar>?) -> Int32 {
    guard let jsonPtr = jsonPtr,
          let data = String(cString: jsonPtr).data(using: .utf8),
          let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return 0 }
    if dict["op"] as? String == "activity" {
        GlideAnnotationOverlay.shared.point(x: nil, y: nil, label: dict["label"] as? String)
        return 1
    }
    if dict["op"] as? String == "capturing" {
        GlideAnnotationOverlay.shared.setCapturing(dict["on"] as? Bool ?? false)
        return 1
    }
    guard execDesktopAction(dict) else { return 0 }
    if GlideHUDController.shared.openState() {
        GlideAnnotationOverlay.shared.point(x: nil, y: nil, label: nil)
    }
    return 1
}

@_cdecl("vouy_glide_clear_annotations")
public func vouyGlideClearAnnotations() {
    GlideAnnotationOverlay.shared.clear()
}

@_cdecl("vouy_glide_screen_context")
public func vouyGlideScreenContext(_ buf: UnsafeMutablePointer<CChar>?, _ cap: Int) -> Int {
    let bounds = CGDisplayBounds(CGMainDisplayID())
    let app = NSWorkspace.shared.frontmostApplication
    let appName = app?.localizedName ?? "Desktop"
    var elements: [[String: Any]] = []
    if AXIsProcessTrusted(), let pid = app?.processIdentifier {
        let axApp = AXUIElementCreateApplication(pid)
        var winRef: CFTypeRef?
        if AXUIElementCopyAttributeValue(axApp, kAXFocusedWindowAttribute as CFString, &winRef) == .success, let win = winRef {
            collectAXElements(win as! AXUIElement, screenBounds: bounds, depth: 0, out: &elements)
        }
    }
    let payload: [String: Any] = [
        "app": appName,
        "ax_trusted": AXIsProcessTrusted(),
        "screen_w": Int(bounds.width),
        "screen_h": Int(bounds.height),
        "elements": elements,
    ]
    guard let data = try? JSONSerialization.data(withJSONObject: payload),
          let s = String(data: data, encoding: .utf8),
          let buf = buf, cap > 1 else { return 0 }
    let utf8 = Array(s.utf8)
    let n = min(utf8.count, cap - 1)
    if n > 0 {
        _ = utf8.withUnsafeBytes { ptr in memcpy(buf, ptr.baseAddress!, n) }
    }
    buf[n] = 0
    return n
}
