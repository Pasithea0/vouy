import AppKit

// The see-through window. GPUI's own blur strips the material's tint and
// saturation, which leaves a flat grey, so the system material is placed here.

private let backName = NSUserInterfaceItemIdentifier("vouy.window.glass")

/// `on` puts the system material behind everything GPUI draws, `dark` picks its look.
@_cdecl("vouy_window_glass")
public func vouyWindowGlass(_ view: UnsafeMutableRawPointer?, _ on: Int32, _ dark: Int32) {
    guard let view, let content = Unmanaged<NSView>.fromOpaque(view).takeUnretainedValue().window?.contentView else { return }
    let old = content.subviews.first { $0.identifier == backName } as? NSVisualEffectView
    if on == 0 {
        old?.removeFromSuperview()
        return
    }
    let back = old ?? NSVisualEffectView(frame: content.bounds)
    // More translucent behind-window glass so desktop color breathes through cleanly.
    back.material = dark != 0 ? .hudWindow : .popover
    back.blendingMode = .behindWindow
    // Stays the same when another app is in front, so the window never flashes.
    back.state = .active
    back.appearance = NSAppearance(named: dark != 0 ? .darkAqua : .aqua)
    if old == nil {
        back.identifier = backName
        back.autoresizingMask = [.width, .height]
        content.addSubview(back, positioned: .below, relativeTo: nil)
    }
}
