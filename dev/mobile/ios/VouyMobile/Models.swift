import Foundation

enum MainTab: String, CaseIterable, Identifiable {
    case home
    case crew
    case more

    var id: String { rawValue }

    var title: String {
        switch self {
        case .home: return "Home"
        case .crew: return "Crew"
        case .more: return "More"
        }
    }

    var systemImage: String {
        switch self {
        case .home: return "house"
        case .crew: return "person.2"
        case .more: return "square.grid.2x2"
        }
    }
}

enum ConnectionMode: String, CaseIterable, Identifiable, Codable {
    case local
    case tunnel
    case hosted

    var id: String { rawValue }

    var title: String {
        switch self {
        case .local: return "Local Network"
        case .tunnel: return "Tunnel"
        case .hosted: return "Hosted"
        }
    }

    var subtitle: String {
        switch self {
        case .local: return "LAN IP or Bonjour host on your Wi-Fi"
        case .tunnel: return "Cloudflare / ngrok remote URL"
        case .hosted: return "Always-on Vouy cloud instance"
        }
    }

    var placeholderURL: String {
        switch self {
        case .local: return "http://192.168.1.24:8787"
        case .tunnel: return "https://vouy-mac.trycloudflare.com"
        case .hosted: return "https://vouy.example.com"
        }
    }
}

struct ServerConnectionConfig: Codable, Equatable {
    var mode: ConnectionMode
    var serverURL: String
    var token: String

    static let empty = ServerConnectionConfig(
        mode: .local,
        serverURL: "",
        token: ""
    )

    var normalizedBaseURL: String {
        serverURL
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "/+$", with: "", options: .regularExpression)
    }

    var isConfigured: Bool {
        !normalizedBaseURL.isEmpty
    }
}

struct QRPairingPayload: Equatable {
    let url: String
    let token: String
    let mode: ConnectionMode?

    /// Parses:
    /// 1. `vouy://pair?url=...&token=...&mode=...`
    /// 2. JSON `{ "url": "...", "token": "...", "mode": "local|tunnel|hosted" }`
    /// 3. Direct `http://` or `https://` URL
    static func parse(_ raw: String) -> QRPairingPayload? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }

        if trimmed.hasPrefix("{"), let data = trimmed.data(using: .utf8) {
            struct RawJSON: Decodable {
                let url: String?
                let serverUrl: String?
                let token: String?
                let passkey: String?
                let mode: String?
            }
            if let decoded = try? JSONDecoder().decode(RawJSON.self, from: data),
               let parsedURL = (decoded.url ?? decoded.serverUrl)?.trimmingCharacters(in: .whitespacesAndNewlines),
               !parsedURL.isEmpty {
                let mode = decoded.mode.flatMap(ConnectionMode.init(rawValue:)) ?? inferMode(from: parsedURL)
                return QRPairingPayload(
                    url: parsedURL,
                    token: (decoded.token ?? decoded.passkey ?? "").trimmingCharacters(in: .whitespacesAndNewlines),
                    mode: mode
                )
            }
        }

        if let components = URLComponents(string: trimmed) {
            if components.scheme?.lowercased() == "vouy" {
                let items = components.queryItems ?? []
                let urlValue = items.first(where: { $0.name == "url" || $0.name == "server" })?.value?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                let tokenValue = items.first(where: { $0.name == "token" || $0.name == "passkey" })?.value?
                    .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                let modeValue = items.first(where: { $0.name == "mode" })?.value
                    .flatMap(ConnectionMode.init(rawValue:))

                if let urlValue, !urlValue.isEmpty {
                    return QRPairingPayload(
                        url: urlValue,
                        token: tokenValue,
                        mode: modeValue ?? inferMode(from: urlValue)
                    )
                }
            }

            if let scheme = components.scheme?.lowercased(), scheme == "http" || scheme == "https" {
                return QRPairingPayload(
                    url: trimmed,
                    token: "",
                    mode: inferMode(from: trimmed)
                )
            }
        }

        return nil
    }

    static func inferMode(from urlString: String) -> ConnectionMode {
        let lower = urlString.lowercased()
        if lower.contains("trycloudflare") || lower.contains("ngrok") || lower.contains("tunnel") {
            return .tunnel
        }
        if lower.contains("localhost") || lower.contains("127.0.0.1") || lower.contains(".local") || lower.contains("192.168.") || lower.contains("10.") {
            return .local
        }
        return .hosted
    }
}

struct ChatMessage: Identifiable, Codable, Equatable {
    enum Role: String, Codable {
        case user
        case assistant
        case system
    }

    let id: UUID
    let role: Role
    var text: String
    var meta: String?
    var timestamp: Date
    var isPending: Bool

    init(
        id: UUID = UUID(),
        role: Role,
        text: String,
        meta: String? = nil,
        timestamp: Date = Date(),
        isPending: Bool = false
    ) {
        self.id = id
        self.role = role
        self.text = text
        self.meta = meta
        self.timestamp = timestamp
        self.isPending = isPending
    }
}

struct ChatThreadSummary: Identifiable, Codable, Equatable {
    let id: String
    var title: String
    var projectName: String
    var updatedLabel: String
    var messages: [ChatMessage]
}

struct RemoteProject: Identifiable, Codable, Equatable {
    let id: String
    let name: String
    let path: String
    let threadCount: Int
}

struct CrewMate: Identifiable, Equatable {
    let id: String
    let name: String
    let role: String
}

struct MoreTileItem: Identifiable, Equatable {
    enum Destination: String {
        case projects
        case crew
        case scheduled
        case extensions
        case voice
        case customize
        case connect
        case settings
    }

    let id: Destination
    let title: String
    let subtitle: String
    let systemImage: String

    static let allTiles: [MoreTileItem] = [
        MoreTileItem(id: .projects, title: "Projects", subtitle: "Remote repos & folders", systemImage: "folder"),
        MoreTileItem(id: .crew, title: "Crew", subtitle: "Team mates & threads", systemImage: "person.2"),
        MoreTileItem(id: .scheduled, title: "Scheduled", subtitle: "Tides & automations", systemImage: "clock"),
        MoreTileItem(id: .extensions, title: "Extensions", subtitle: "Tools & integrations", systemImage: "puzzlepiece.extension"),
        MoreTileItem(id: .voice, title: "Voice", subtitle: "Hands-free dictation", systemImage: "waveform"),
        MoreTileItem(id: .customize, title: "Customize", subtitle: "Themes & presets", systemImage: "paintpalette"),
        MoreTileItem(id: .connect, title: "Connect", subtitle: "QR & server modes", systemImage: "qrcode.viewfinder"),
        MoreTileItem(id: .settings, title: "Settings", subtitle: "Account & remote host", systemImage: "gearshape")
    ]
}
