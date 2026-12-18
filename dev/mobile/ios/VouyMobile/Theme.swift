import SwiftUI

// MARK: - Vouy Minimal Design System
// Zero harsh borders, zero glow effects, zero shadows, zero status dots.

enum VouyPreset: String, CaseIterable, Identifiable, Codable {
    case paper
    case graphite
    case midnight
    case sky
    case sage
    case linen

    var id: String { rawValue }

    var label: String {
        switch self {
        case .paper: return "Paper"
        case .graphite: return "Graphite"
        case .midnight: return "Midnight"
        case .sky: return "Sky"
        case .sage: return "Sage"
        case .linen: return "Linen"
        }
    }

    var darkOverride: Bool? {
        switch self {
        case .paper, .sky, .sage, .linen: return false
        case .graphite, .midnight: return true
        }
    }
}

struct VouyPalette {
    let canvas: Color
    let surface: Color
    let bubble: Color
    let composer: Color
    let field: Color
    let selected: Color
    let hover: Color
    let text: Color
    let soft: Color
    let muted: Color
    let faint: Color
    let accent: Color
    let onAccent: Color
    let washPrimary: Color
    let washSecondary: Color
    let washTertiary: Color
    let danger: Color
    let isDark: Bool

    static func resolve(colorScheme: ColorScheme, preset: VouyPreset) -> VouyPalette {
        let dark = preset.darkOverride ?? (colorScheme == .dark)

        switch preset {
        case .midnight:
            return VouyPalette(
                canvas: Color(hex: 0x0A0E17),
                surface: Color(hex: 0x121824),
                bubble: Color(hex: 0x171F2E),
                composer: Color(hex: 0x151C2A),
                field: Color(hex: 0x1B2333),
                selected: Color.white.opacity(0.11),
                hover: Color.white.opacity(0.06),
                text: Color(hex: 0xF0F4FA),
                soft: Color(hex: 0xD6DFEE),
                muted: Color(hex: 0x8F9BB0),
                faint: Color(hex: 0x5F6B80),
                accent: Color(hex: 0x58A6FF),
                onAccent: Color(hex: 0x08101C),
                washPrimary: Color(hex: 0x1E3FD8),
                washSecondary: Color(hex: 0x38BDF8),
                washTertiary: Color(hex: 0x58A6FF),
                danger: Color(hex: 0xF87171),
                isDark: true
            )
        case .sky:
            return VouyPalette(
                canvas: Color(hex: 0xF4F8FD),
                surface: Color(hex: 0xEAF1FA),
                bubble: Color(hex: 0xE7EFF9),
                composer: Color(hex: 0xE9F0FA),
                field: Color(hex: 0xE3ECF8),
                selected: Color(hex: 0x0F1B2D).opacity(0.09),
                hover: Color(hex: 0x0F1B2D).opacity(0.05),
                text: Color(hex: 0x0F1B2D),
                soft: Color(hex: 0x263449),
                muted: Color(hex: 0x5B6B82),
                faint: Color(hex: 0x8A99AE),
                accent: Color(hex: 0x2563EB),
                onAccent: .white,
                washPrimary: Color(hex: 0x2563EB),
                washSecondary: Color(hex: 0x38BDF8),
                washTertiary: Color(hex: 0xA5D8FF),
                danger: Color(hex: 0xDC2626),
                isDark: false
            )
        case .sage:
            return VouyPalette(
                canvas: Color(hex: 0xF3F8F4),
                surface: Color(hex: 0xE9F1EB),
                bubble: Color(hex: 0xE7EFE9),
                composer: Color(hex: 0xE8F0EA),
                field: Color(hex: 0xE2ECE5),
                selected: Color(hex: 0x122218).opacity(0.09),
                hover: Color(hex: 0x122218).opacity(0.05),
                text: Color(hex: 0x122218),
                soft: Color(hex: 0x243A2C),
                muted: Color(hex: 0x5B7163),
                faint: Color(hex: 0x879D8F),
                accent: Color(hex: 0x16804A),
                onAccent: .white,
                washPrimary: Color(hex: 0x1E3FD8),
                washSecondary: Color(hex: 0x38BDF8),
                washTertiary: Color(hex: 0xA5D8FF),
                danger: Color(hex: 0xDC2626),
                isDark: false
            )
        case .linen:
            return VouyPalette(
                canvas: Color(hex: 0xF8F5EF),
                surface: Color(hex: 0xEFEAE1),
                bubble: Color(hex: 0xEDE8DE),
                composer: Color(hex: 0xEEE9DF),
                field: Color(hex: 0xE9E3D8),
                selected: Color(hex: 0x1F1914).opacity(0.09),
                hover: Color(hex: 0x1F1914).opacity(0.05),
                text: Color(hex: 0x1F1914),
                soft: Color(hex: 0x382E26),
                muted: Color(hex: 0x706459),
                faint: Color(hex: 0x9C8F82),
                accent: Color(hex: 0xC2591A),
                onAccent: .white,
                washPrimary: Color(hex: 0x1E3FD8),
                washSecondary: Color(hex: 0x38BDF8),
                washTertiary: Color(hex: 0xA5D8FF),
                danger: Color(hex: 0xDC2626),
                isDark: false
            )
        case .graphite, .paper:
            if dark {
                return VouyPalette(
                    canvas: Color(hex: 0x0A0A0A),
                    surface: Color(hex: 0x151515),
                    bubble: Color(hex: 0x1C1C1C),
                    composer: Color(hex: 0x181818),
                    field: Color(hex: 0x1F1F1F),
                    selected: Color.white.opacity(0.115),
                    hover: Color.white.opacity(0.065),
                    text: Color(hex: 0xF2F2F2),
                    soft: Color(hex: 0xDADADA),
                    muted: Color(hex: 0x9A9A9A),
                    faint: Color(hex: 0x6C6C6C),
                    accent: Color(hex: 0xF2F2F2),
                    onAccent: Color(hex: 0x0A0A0A),
                    washPrimary: Color(hex: 0x1E3FD8),
                    washSecondary: Color(hex: 0x38BDF8),
                    washTertiary: Color(hex: 0xA5D8FF),
                    danger: Color(hex: 0xF87171),
                    isDark: true
                )
            } else {
                return VouyPalette(
                    canvas: Color(hex: 0xFFFFFF),
                    surface: Color(hex: 0xF4F4F4),
                    bubble: Color(hex: 0xF1F1F1),
                    composer: Color(hex: 0xF3F3F3),
                    field: Color(hex: 0xEFEFEF),
                    selected: Color.black.opacity(0.095),
                    hover: Color.black.opacity(0.055),
                    text: Color(hex: 0x111111),
                    soft: Color(hex: 0x2A2A2A),
                    muted: Color(hex: 0x6E6E6E),
                    faint: Color(hex: 0x9B9B9B),
                    accent: Color(hex: 0x111111),
                    onAccent: .white,
                    washPrimary: Color(hex: 0x1E3FD8),
                    washSecondary: Color(hex: 0x38BDF8),
                    washTertiary: Color(hex: 0xA5D8FF),
                    danger: Color(hex: 0xDC2626),
                    isDark: false
                )
            }
        }
    }
}

enum VouyRadius {
    static let pill: CGFloat = 999
    static let bubble: CGFloat = 20
    static let tile: CGFloat = 20
    static let card: CGFloat = 18
    static let sheet: CGFloat = 26
}

extension Color {
    init(hex: UInt32, alpha: Double = 1.0) {
        let r = Double((hex >> 16) & 0xFF) / 255.0
        let g = Double((hex >> 8) & 0xFF) / 255.0
        let b = Double(hex & 0xFF) / 255.0
        self.init(.sRGB, red: r, green: g, blue: b, opacity: alpha)
    }
}

// MARK: - Soft Animated Blue / Accent Wash (Desktop Horizon Parity)

struct AnimatedSkyWash: View {
    let palette: VouyPalette
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        TimelineView(.animation(paused: reduceMotion)) { timeline in
            let time = timeline.date.timeIntervalSinceReferenceDate
            let driftX = reduceMotion ? 0.0 : sin(time * 0.24) * 0.14
            let driftY = reduceMotion ? 0.0 : cos(time * 0.18) * 0.06

            GeometryReader { geo in
                ZStack {
                    palette.canvas

                    RadialGradient(
                        colors: [
                            palette.washSecondary.opacity(palette.isDark ? 0.24 : 0.20),
                            palette.washPrimary.opacity(palette.isDark ? 0.18 : 0.11),
                            palette.canvas.opacity(0.0)
                        ],
                        center: UnitPoint(x: 0.28 + driftX, y: 0.10 + driftY),
                        startRadius: 16,
                        endRadius: geo.size.width * 0.92
                    )

                    RadialGradient(
                        colors: [
                            palette.washTertiary.opacity(palette.isDark ? 0.18 : 0.28),
                            palette.washSecondary.opacity(palette.isDark ? 0.10 : 0.08),
                            palette.canvas.opacity(0.0)
                        ],
                        center: UnitPoint(x: 0.74 - driftX * 0.8, y: 0.14 - driftY * 0.7),
                        startRadius: 12,
                        endRadius: geo.size.width * 0.82
                    )

                    LinearGradient(
                        colors: [
                            palette.canvas.opacity(0.0),
                            palette.canvas.opacity(0.65),
                            palette.canvas
                        ],
                        startPoint: UnitPoint(x: 0.5, y: 0.16),
                        endPoint: UnitPoint(x: 0.5, y: 0.62)
                    )
                }
            }
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
    }
}
