import AppKit

let w: CGFloat = 1280, h: CGFloat = 800
let image = NSImage(size: NSSize(width: w, height: h))
image.lockFocus()
NSColor(srgbRed: 0.035, green: 0.037, blue: 0.04, alpha: 1).setFill()
NSRect(x: 0, y: 0, width: w, height: h).fill()
let glow = NSGradient(colors: [NSColor(white: 1, alpha: 0.05), NSColor(white: 1, alpha: 0)])!
glow.draw(in: NSRect(x: 0, y: h - 380, width: w, height: 380), angle: 270)
let mark = NSAttributedString(string: "Vouy", attributes: [
    .font: NSFont.systemFont(ofSize: 54, weight: .heavy),
    .foregroundColor: NSColor(white: 0.97, alpha: 1),
    .kern: -2.2,
])
let ms = mark.size()
mark.draw(at: NSPoint(x: (w - ms.width) / 2, y: h - 150))
let line = NSAttributedString(string: "Drag Vouy into Applications", attributes: [
    .font: NSFont.systemFont(ofSize: 24, weight: .medium),
    .foregroundColor: NSColor(white: 0.55, alpha: 1),
])
let ls = line.size()
line.draw(at: NSPoint(x: (w - ls.width) / 2, y: 120))
let arrow = NSBezierPath()
let y: CGFloat = 400
arrow.move(to: NSPoint(x: 560, y: y))
arrow.line(to: NSPoint(x: 720, y: y))
arrow.move(to: NSPoint(x: 700, y: y + 16))
arrow.line(to: NSPoint(x: 722, y: y))
arrow.line(to: NSPoint(x: 700, y: y - 16))
arrow.lineWidth = 3.5
arrow.lineCapStyle = .round
arrow.lineJoinStyle = .round
NSColor(white: 0.42, alpha: 1).setStroke()
arrow.stroke()
image.unlockFocus()
let rep = NSBitmapImageRep(data: image.tiffRepresentation!)!
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
