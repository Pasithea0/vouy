import AppKit
import ApplicationServices
import AVFoundation
import CoreGraphics
import Foundation

private final class GlideWaveformView: NSView {
    var level: Float = 0.0
    var active: Bool = false
    var busy: Bool = false
    var speaking: Bool = false
    private var phase: CGFloat = 0.0
    private var timer: Timer?
    private let barCount = 7
    private var smoothBars: [CGFloat] = Array(repeating: 0.15, count: 7)

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
    }

    required init?(coder: NSCoder) {
        fatalError()
    }

    func startAnimating() {
        guard timer == nil else { return }
        timer = Timer.scheduledTimer(withTimeInterval: 1.0 / 30.0, repeats: true) { [weak self] _ in
            self?.tick()
        }
    }

    func stopAnimating() {
        timer?.invalidate()
        timer = nil
    }

    private func tick() {
        phase += busy ? 0.24 : (speaking ? 0.22 : 0.14)
        let weights: [CGFloat] = [0.45, 0.78, 0.95, 1.0, 0.92, 0.72, 0.42]
        let base = CGFloat(max(0.0, min(1.0, level)))
        for i in 0..<barCount {
            let wave = 0.5 + 0.5 * sin(phase + CGFloat(i) * 0.72)
            let target: CGFloat
            if speaking {
                target = 0.28 + 0.68 * wave * weights[i]
            } else if busy {
                target = 0.22 + 0.48 * wave * weights[i]
            } else if active {
                target = max(0.16, (0.18 + base * 0.92) * (0.55 + 0.45 * wave) * weights[i])
            } else {
                target = 0.14
            }
            smoothBars[i] = smoothBars[i] * 0.55 + target * 0.45
        }
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        let w = bounds.width
        let h = bounds.height
        let barW: CGFloat = 3.2
        let gap: CGFloat = 3.4
        let totalW = CGFloat(barCount) * barW + CGFloat(barCount - 1) * gap
        let startX = (w - totalW) * 0.5
        let isDark = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua

        let color: NSColor
        if active || speaking || busy {
            color = isDark ? NSColor.white : NSColor.black
        } else {
            color = (isDark ? NSColor.white : NSColor.black).withAlphaComponent(0.45)
        }
        color.setFill()

        for i in 0..<barCount {
            let barH = max(4.0, (h - 6.0) * smoothBars[i])
            let x = startX + CGFloat(i) * (barW + gap)
            let y = (h - barH) * 0.5
            let path = NSBezierPath(roundedRect: NSRect(x: x, y: y, width: barW, height: barH), xRadius: barW * 0.5, yRadius: barW * 0.5)
            path.fill()
        }
    }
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

private final class GlideAnnotationOverlay {
    static let shared = GlideAnnotationOverlay()
    private var window: NSWindow?
    private var canvas: GlideAnnotationCanvas?
    private var clearTimer: Timer?

    private func ensureWindow() {
        if window != nil { return }
        guard let screen = NSScreen.main else { return }
        let w = NSWindow(contentRect: screen.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        w.isOpaque = false
        w.backgroundColor = .clear
        w.ignoresMouseEvents = true
        w.level = .screenSaver
        w.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        let c = GlideAnnotationCanvas(frame: NSRect(origin: .zero, size: screen.frame.size))
        w.contentView = c
        window = w
        canvas = c
    }

    func add(kind: String, x: CGFloat, y: CGFloat, w: CGFloat, h: CGFloat, text: String) {
        DispatchQueue.main.async {
            self.ensureWindow()
            guard let win = self.window, let c = self.canvas else { return }
            if let screen = NSScreen.main {
                win.setFrame(screen.frame, display: false)
                c.frame = NSRect(origin: .zero, size: screen.frame.size)
            }
            c.items.append(GlideAnnotation(kind: kind, x: x, y: y, w: w, h: h, text: text, expiresAt: Date().timeIntervalSince1970 + 3.2))
            win.orderFrontRegardless()
            c.needsDisplay = true
            self.clearTimer?.invalidate()
            self.clearTimer = Timer.scheduledTimer(withTimeInterval: 3.3, repeats: false) { _ in
                c.needsDisplay = true
                if c.items.isEmpty {
                    win.orderOut(nil)
                }
            }
        }
    }

    func clear() {
        DispatchQueue.main.async {
            self.canvas?.items.removeAll()
            self.canvas?.needsDisplay = true
            self.window?.orderOut(nil)
        }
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
    private var waveform: GlideWaveformView?
    private var inputField: NSTextField?
    private var modelPopup: NSPopUpButton?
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

        let glass: NSView
        if #available(macOS 26.0, *) {
            let g = NSGlassEffectView(frame: container.bounds)
            g.cornerRadius = height * 0.5
            g.autoresizingMask = [.width, .height]
            glass = g
        } else {
            let v = NSVisualEffectView(frame: container.bounds)
            v.material = .hudWindow
            v.blendingMode = .behindWindow
            v.state = .active
            v.wantsLayer = true
            v.layer?.cornerRadius = height * 0.5
            v.layer?.masksToBounds = true
            v.autoresizingMask = [.width, .height]
            glass = v
        }
        container.addSubview(glass)

        let waveBtn = NSButton(frame: NSRect(x: 12, y: 8, width: 42, height: 30))
        waveBtn.title = ""
        waveBtn.isBordered = false
        waveBtn.target = self
        waveBtn.action = #selector(onToggleVoice)
        let wave = GlideWaveformView(frame: waveBtn.bounds)
        wave.autoresizingMask = [.width, .height]
        waveBtn.addSubview(wave)
        container.addSubview(waveBtn)

        let field = NSTextField(frame: NSRect(x: 60, y: 12, width: 242, height: 22))
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.font = NSFont.systemFont(ofSize: 13.5, weight: .medium)
        field.placeholderString = "Talk live or type..."
        field.delegate = self
        field.target = self
        field.action = #selector(onSubmitText)
        container.addSubview(field)

        let popup = NSPopUpButton(frame: NSRect(x: 306, y: 10, width: 136, height: 26), pullsDown: false)
        popup.isBordered = false
        popup.font = NSFont.systemFont(ofSize: 12, weight: .medium)
        popup.target = self
        popup.action = #selector(onSelectModel)
        container.addSubview(popup)

        let scr = NSButton(frame: NSRect(x: 444, y: 9, width: 28, height: 28))
        scr.isBordered = false
        scr.image = NSImage(systemSymbolName: "macwindow", accessibilityDescription: "Watch screen")
        scr.contentTintColor = .secondaryLabelColor
        scr.target = self
        scr.action = #selector(onToggleScreen)
        container.addSubview(scr)

        let stop = NSButton(frame: NSRect(x: 474, y: 9, width: 26, height: 28))
        stop.isBordered = false
        stop.image = NSImage(systemSymbolName: "xmark", accessibilityDescription: "Close Glide")
        stop.contentTintColor = .secondaryLabelColor
        stop.target = self
        stop.action = #selector(onCloseOrStop)
        container.addSubview(stop)

        p.contentView = container
        panel = p
        waveform = wave
        inputField = field
        modelPopup = popup
        screenBtn = scr
        stopBtn = stop
    }

    func show(modelsJson: String, selected: String) {
        lock.lock()
        isOpen = true
        lock.unlock()
        DispatchQueue.main.async {
            self.buildPanel()
            self.updateModels(modelsJson: modelsJson, selected: selected)
            self.panel?.orderFrontRegardless()
            self.waveform?.startAnimating()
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
            self.waveform?.stopAnimating()
            self.panel?.orderOut(nil)
            GlideAnnotationOverlay.shared.clear()
            if let m = self.globalEscMonitor {
                NSEvent.removeMonitor(m)
                self.globalEscMonitor = nil
            }
        }
    }

    func updateModels(modelsJson: String, selected: String) {
        guard let popup = modelPopup else { return }
        popup.removeAllItems()
        var list: [String] = []
        if let data = modelsJson.data(using: .utf8),
           let arr = try? JSONSerialization.jsonObject(with: data) as? [String] {
            list = arr
        }
        if list.isEmpty {
            list = [selected.isEmpty ? "Active model" : selected]
        }
        for item in list {
            popup.addItem(withTitle: item)
        }
        if !selected.isEmpty, popup.itemTitles.contains(selected) {
            popup.selectItem(withTitle: selected)
        }
    }

    func setState(status: String, transcript: String, flags: Int32, level: Float) {
        DispatchQueue.main.async {
            let listening = (flags & 1) != 0
            let busy = (flags & 2) != 0
            let speaking = (flags & 4) != 0
            let watching = (flags & 8) != 0

            self.waveform?.active = listening
            self.waveform?.busy = busy
            self.waveform?.speaking = speaking
            self.waveform?.level = level

            if self.inputField?.currentEditor() == nil {
                if !transcript.isEmpty {
                    self.inputField?.stringValue = transcript
                } else if !self.lastTranscript.isEmpty {
                    self.inputField?.stringValue = ""
                }
                if !status.isEmpty {
                    self.inputField?.placeholderString = status
                }
            }
            self.lastTranscript = transcript
            self.screenBtn?.contentTintColor = watching ? NSColor.labelColor : NSColor.secondaryLabelColor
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
        if waveform?.busy == true || waveform?.speaking == true {
            pushEvent(["type": "stop"])
        } else {
            hide()
            pushEvent(["type": "close"])
        }
    }

    @objc private func onSelectModel() {
        guard let title = modelPopup?.selectedItem?.title, !title.isEmpty else { return }
        pushEvent(["type": "model", "model": title])
    }

    @objc private func onSubmitText() {
        guard let field = inputField else { return }
        let text = field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.isEmpty { return }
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

private func screenPoint(_ nx: Double, _ ny: Double) -> CGPoint {
    let bounds = CGDisplayBounds(CGMainDisplayID())
    let x = bounds.origin.x + bounds.size.width * CGFloat(max(0.0, min(1.0, nx)))
    let y = bounds.origin.y + bounds.size.height * CGFloat(max(0.0, min(1.0, ny)))
    return CGPoint(x: x, y: y)
}

private func execDesktopAction(_ dict: [String: Any]) -> Bool {
    guard let op = dict["op"] as? String else { return false }
    let src = CGEventSource(stateID: .hidSystemState)

    switch op {
    case "open_app":
        guard let appName = dict["app"] as? String, !appName.isEmpty else { return false }
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/open")
        proc.arguments = ["-a", appName]
        try? proc.run()
        return true

    case "open_url":
        guard let urlStr = dict["url"] as? String, let url = URL(string: urlStr) else { return false }
        NSWorkspace.shared.open(url)
        return true

    case "move":
        let pt = screenPoint(dict["x"] as? Double ?? 0.5, dict["y"] as? Double ?? 0.5)
        CGEvent(mouseEventSource: src, mouseType: .mouseMoved, mouseCursorPosition: pt, mouseButton: .left)?.post(tap: .cghidEventTap)
        return true

    case "click", "double_click", "right_click":
        let pt = screenPoint(dict["x"] as? Double ?? 0.5, dict["y"] as? Double ?? 0.5)
        GlideAnnotationOverlay.shared.add(kind: "circle", x: CGFloat(dict["x"] as? Double ?? 0.5), y: CGFloat(dict["y"] as? Double ?? 0.5), w: 0.028, h: 0.045, text: "")
        let isRight = op == "right_click"
        let downType: CGEventType = isRight ? .rightMouseDown : .leftMouseDown
        let upType: CGEventType = isRight ? .rightMouseUp : .leftMouseUp
        let btn: CGMouseButton = isRight ? .right : .left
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
        let p1 = screenPoint(dict["x1"] as? Double ?? 0.5, dict["y1"] as? Double ?? 0.5)
        let p2 = screenPoint(dict["x2"] as? Double ?? 0.5, dict["y2"] as? Double ?? 0.5)
        CGEvent(mouseEventSource: src, mouseType: .leftMouseDown, mouseCursorPosition: p1, mouseButton: .left)?.post(tap: .cghidEventTap)
        let steps = 10
        for i in 1...steps {
            let t = CGFloat(i) / CGFloat(steps)
            let pt = CGPoint(x: p1.x + (p2.x - p1.x) * t, y: p1.y + (p2.y - p1.y) * t)
            CGEvent(mouseEventSource: src, mouseType: .leftMouseDragged, mouseCursorPosition: pt, mouseButton: .left)?.post(tap: .cghidEventTap)
            usleep(8000)
        }
        CGEvent(mouseEventSource: src, mouseType: .leftMouseUp, mouseCursorPosition: p2, mouseButton: .left)?.post(tap: .cghidEventTap)
        return true

    case "scroll":
        let dy = Int32(dict["dy"] as? Int ?? -240)
        let dx = Int32(dict["dx"] as? Int ?? 0)
        CGEvent(scrollWheelEvent2Source: src, units: .pixel, wheelCount: 2, wheel1: dy, wheel2: dx, wheel3: 0)?.post(tap: .cghidEventTap)
        return true

    case "type":
        guard let text = dict["text"] as? String, !text.isEmpty else { return false }
        for scalar in text.utf16 {
            var ch = scalar
            if let down = CGEvent(keyboardEventSource: src, virtualKey: 0, keyDown: true) {
                down.keyboardSetUnicodeString(stringLength: 1, unicodeString: &ch)
                down.post(tap: .cghidEventTap)
            }
            if let up = CGEvent(keyboardEventSource: src, virtualKey: 0, keyDown: false) {
                up.keyboardSetUnicodeString(stringLength: 1, unicodeString: &ch)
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
    return execDesktopAction(dict) ? 1 : 0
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
