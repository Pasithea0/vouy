import AppKit
import Foundation

// The desktop pet's window. GPUI draws it; this only does what GPUI has no call
// for: placing it, keeping it quiet, and letting clicks through around the body.
// Frames are in points from the top left of the main screen.

private struct Pet {
    weak var window: NSWindow?
    /// The body, from the top left of the window.
    var body: NSRect
}

private var pets: [Int: Pet] = [:]
private var monitors: [Any] = []

private func window(_ view: UnsafeMutableRawPointer?) -> NSWindow? {
    view.flatMap { Unmanaged<NSView>.fromOpaque($0).takeUnretainedValue().window }
}

private func ground() -> CGFloat {
    NSScreen.screens.first?.frame.maxY ?? 0
}

private func followMouse() {
    let at = NSEvent.mouseLocation
    // A press that began on the pet belongs to it until the button is up.
    let pressed = NSEvent.pressedMouseButtons != 0
    for pet in pets.values {
        guard let w = pet.window, !(pressed && !w.ignoresMouseEvents) else { continue }
        let x = (at.x - w.frame.minX - pet.body.midX) / max(pet.body.width / 2, 1)
        let y = (w.frame.maxY - at.y - pet.body.midY) / max(pet.body.height / 2, 1)
        let outside = x * x + y * y > 1
        if w.ignoresMouseEvents != outside { w.ignoresMouseEvents = outside }
    }
}

/// `keys`: the window may take the keyboard. A zero body means the whole window takes clicks.
@_cdecl("vouy_pet_setup")
public func vouyPetSetup(_ view: UnsafeMutableRawPointer?, _ top: Int32, _ keys: Int32, _ x: Double, _ y: Double, _ w: Double, _ h: Double) {
    guard let win = window(view) else { return }
    DispatchQueue.main.async {
        win.hasShadow = false
        win.level = top != 0 ? .floating : .normal
        win.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        win.animationBehavior = .none
        win.hidesOnDeactivate = false
        win.canHide = false
        win.isExcludedFromWindowsMenu = true
        if let panel = win as? NSPanel { panel.becomesKeyOnlyIfNeeded = keys == 0 }
        guard w > 0 else { return }
        pets[Int(bitPattern: view)] = Pet(window: win, body: NSRect(x: x, y: y, width: w, height: h))
        if monitors.isEmpty {
            let events: NSEvent.EventTypeMask = [.mouseMoved, .leftMouseDragged, .leftMouseUp]
            if let m = NSEvent.addGlobalMonitorForEvents(matching: events, handler: { _ in followMouse() }) { monitors.append(m) }
            if let m = NSEvent.addLocalMonitorForEvents(matching: events, handler: { followMouse(); return $0 }) { monitors.append(m) }
        }
        followMouse()
    }
}

private let glassName = NSUserInterfaceItemIdentifier("vouy-pet-glass")

private func glass(in win: NSWindow) -> NSView? {
    win.contentView?.subviews.first { $0.identifier == glassName }
}

/// Puts the system's glass behind a bubble. It stays hidden until the bubble has its size.
@_cdecl("vouy_pet_glass")
public func vouyPetGlass(_ view: UnsafeMutableRawPointer?, _ radius: Double, _ dark: Int32) {
    guard let win = window(view) else { return }
    DispatchQueue.main.async {
        guard let content = win.contentView else { return }
        win.appearance = NSAppearance(named: dark != 0 ? .darkAqua : .aqua)
        let back: NSView
        if let old = glass(in: win) {
            back = old
        } else {
            // Looked up by name, so this builds and runs on systems without Liquid Glass.
            if let kind = NSClassFromString("NSGlassEffectView") as? NSView.Type {
                back = kind.init(frame: content.bounds)
            } else {
                let blur = NSVisualEffectView(frame: content.bounds)
                blur.material = .popover
                blur.blendingMode = .behindWindow
                blur.state = .active
                back = blur
            }
            back.identifier = glassName
            back.autoresizingMask = [.width, .height]
            back.isHidden = true
            content.addSubview(back, positioned: .below, relativeTo: nil)
        }
        if let blur = back as? NSVisualEffectView {
            let r = CGFloat(radius)
            let mask = NSImage(size: NSSize(width: r * 2 + 1, height: r * 2 + 1), flipped: false) { box in
                NSColor.black.setFill()
                NSBezierPath(roundedRect: box, xRadius: r, yRadius: r).fill()
                return true
            }
            mask.capInsets = NSEdgeInsets(top: r, left: r, bottom: r, right: r)
            mask.resizingMode = .stretch
            blur.maskImage = mask
        } else {
            back.setValue(radius, forKey: "cornerRadius")
        }
    }
}

@_cdecl("vouy_pet_forget")
public func vouyPetForget(_ view: UnsafeMutableRawPointer?) {
    let key = Int(bitPattern: view)
    DispatchQueue.main.async {
        pets.removeValue(forKey: key)
        pets = pets.filter { $0.value.window != nil }
        if pets.isEmpty {
            monitors.forEach(NSEvent.removeMonitor)
            monitors = []
        }
    }
}

@_cdecl("vouy_pet_place")
public func vouyPetPlace(_ view: UnsafeMutableRawPointer?, _ x: Double, _ y: Double, _ w: Double, _ h: Double) {
    guard let win = window(view) else { return }
    DispatchQueue.main.async {
        win.setFrame(NSRect(x: x, y: ground() - y - h, width: w, height: h), display: true)
        glass(in: win)?.isHidden = false
    }
}

@_cdecl("vouy_pet_frame")
public func vouyPetFrame(_ view: UnsafeMutableRawPointer?, _ out: UnsafeMutablePointer<Double>) -> Int32 {
    guard let f = window(view)?.frame else { return 0 }
    out[0] = f.minX; out[1] = ground() - f.maxY; out[2] = f.width; out[3] = f.height
    return 1
}

/// Usable areas, without the menu bar and the Dock. The main screen comes first.
@_cdecl("vouy_pet_screens")
public func vouyPetScreens(_ out: UnsafeMutablePointer<Double>, _ max: Int32) -> Int32 {
    let screens = NSScreen.screens.prefix(Int(max))
    for (i, s) in screens.enumerated() {
        let f = s.visibleFrame
        out[i * 4] = f.minX; out[i * 4 + 1] = ground() - f.maxY; out[i * 4 + 2] = f.width; out[i * 4 + 3] = f.height
    }
    return Int32(screens.count)
}

@_cdecl("vouy_pet_pressed")
public func vouyPetPressed() -> Int32 {
    NSEvent.pressedMouseButtons != 0 ? 1 : 0
}
