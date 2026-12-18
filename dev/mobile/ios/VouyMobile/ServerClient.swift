import Foundation
import Security
import SwiftUI

// MARK: - Keychain Persistence

private enum KeychainStorage {
    private static let service = "com.vouy.mobile.connection"
    private static let account = "remote-server-config"

    static func save(_ config: ServerConnectionConfig) {
        guard let data = try? JSONEncoder().encode(config) else { return }
        delete()

        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        ]
        SecItemAdd(query as CFDictionary, nil)
    }

    static func load() -> ServerConnectionConfig? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne
        ]
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        guard status == errSecSuccess, let data = result as? Data else { return nil }
        return try? JSONDecoder().decode(ServerConnectionConfig.self, from: data)
    }

    static func delete() {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account
        ]
        SecItemDelete(query as CFDictionary)
    }
}

// MARK: - Remote Server Client & App Store

enum ServerClientError: LocalizedError {
    case notConfigured
    case invalidURL
    case httpStatus(Int, String)
    case decodingFailed

    var errorDescription: String? {
        switch self {
        case .notConfigured:
            return "No Vouy desktop server is connected yet."
        case .invalidURL:
            return "Invalid server URL."
        case .httpStatus(let code, let detail):
            return detail.isEmpty ? "Server returned HTTP \(code)." : detail
        case .decodingFailed:
            return "Unexpected response format from server."
        }
    }
}

@MainActor
final class VouyStore: ObservableObject {
    @Published var selectedTab: MainTab = .home
    @Published var isDrawerOpen: Bool = false
    @Published var showVoiceSheet: Bool = false
    @Published var activeMoreDestination: MoreTileItem.Destination?

    @Published var preset: VouyPreset = .paper {
        didSet {
            UserDefaults.standard.set(preset.rawValue, forKey: "vouy.mobile.preset")
        }
    }

    @Published var connection: ServerConnectionConfig = .empty
    @Published var isConnected: Bool = false
    @Published var serverSummary: String = "Not connected"
    @Published var remoteOS: String = ""
    @Published var tunnelURL: String = ""

    @Published var projects: [RemoteProject] = []
    @Published var selectedProjectPath: String = ""
    @Published var chats: [ChatThreadSummary] = []
    @Published var activeChatID: String = ""
    @Published var homeMessages: [ChatMessage] = []
    @Published var isSendingHome: Bool = false

    @Published var crewMates: [CrewMate] = [
        CrewMate(id: "all", name: "Crew", role: "Shared team room"),
        CrewMate(id: "planner", name: "Planner", role: "Architecture & scope"),
        CrewMate(id: "builder", name: "Builder", role: "Implementation & diffs"),
        CrewMate(id: "reviewer", name: "Reviewer", role: "Checks & edge cases")
    ]
    @Published var selectedCrewMateID: String = "all"
    @Published var crewMessages: [ChatMessage] = [
        ChatMessage(
            role: .assistant,
            text: "Crew is connected to your desktop workspace. Ask for a status check, hand off a task, or coordinate across projects.",
            meta: "Crew"
        )
    ]
    @Published var isSendingCrew: Bool = false

    private let session: URLSession

    init() {
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = 45
        config.timeoutIntervalForResource = 90
        self.session = URLSession(configuration: config)

        if let rawPreset = UserDefaults.standard.string(forKey: "vouy.mobile.preset"),
           let savedPreset = VouyPreset(rawValue: rawPreset) {
            self.preset = savedPreset
        }

        if let saved = KeychainStorage.load() {
            self.connection = saved
            if saved.isConfigured {
                self.serverSummary = "\(saved.mode.title) · Saved"
            }
        }

        seedSampleChatsIfEmpty()

        if connection.isConfigured {
            Task {
                await refreshRemoteState()
            }
        }
    }

    private func seedSampleChatsIfEmpty() {
        if chats.isEmpty {
            let welcomeThread = ChatThreadSummary(
                id: "local-welcome",
                title: "Desktop workspace check",
                projectName: "vouy",
                updatedLabel: "Today",
                messages: []
            )
            chats = [welcomeThread]
            activeChatID = welcomeThread.id
        }
    }

    // MARK: - Pairing & Connection

    func applyQRPayload(_ raw: String) -> QRPairingPayload? {
        guard let payload = QRPairingPayload.parse(raw) else { return nil }
        connection = ServerConnectionConfig(
            mode: payload.mode ?? QRPairingPayload.inferMode(from: payload.url),
            serverURL: payload.url,
            token: payload.token
        )
        KeychainStorage.save(connection)
        return payload
    }

    func saveAndConnect(mode: ConnectionMode, url: String, tokenOrPasskey: String) async -> (Bool, String) {
        var config = ServerConnectionConfig(
            mode: mode,
            serverURL: url.trimmingCharacters(in: .whitespacesAndNewlines),
            token: tokenOrPasskey.trimmingCharacters(in: .whitespacesAndNewlines)
        )

        guard config.isConfigured else {
            return (false, "Enter a valid Vouy server URL.")
        }

        connection = config
        KeychainStorage.save(connection)

        // 1. Check /health first
        do {
            _ = try await requestJSON(path: "/health", method: "GET", body: nil, useAuth: false, timeout: 8)
        } catch {
            isConnected = false
            serverSummary = "Unreachable"
            return (false, error.localizedDescription)
        }

        // 2. Try /api/status with current token; if unauthorized and user passed a passkey/password, exchange via /auth/login
        do {
            try await fetchStatusAndProjects()
            return (true, "Connected via \(mode.title)")
        } catch ServerClientError.httpStatus(401, _) where !config.token.isEmpty {
            if let exchanged = try? await loginWithPasskey(config.token, baseURL: config.normalizedBaseURL) {
                config.token = exchanged
                connection = config
                KeychainStorage.save(connection)
                do {
                    try await fetchStatusAndProjects()
                    return (true, "Authenticated and connected")
                } catch {
                    isConnected = false
                    return (false, error.localizedDescription)
                }
            }
            isConnected = false
            serverSummary = "Token rejected"
            return (false, "Invalid token or passkey.")
        } catch {
            isConnected = false
            serverSummary = "Check failed"
            return (false, error.localizedDescription)
        }
    }

    func disconnect() {
        connection = .empty
        isConnected = false
        serverSummary = "Not connected"
        remoteOS = ""
        tunnelURL = ""
        projects = []
        KeychainStorage.delete()
    }

    func refreshRemoteState() async {
        guard connection.isConfigured else {
            isConnected = false
            serverSummary = "Not connected"
            return
        }
        do {
            try await fetchStatusAndProjects()
        } catch {
            isConnected = false
            serverSummary = "\(connection.mode.title) · Offline"
        }
    }

    private func loginWithPasskey(_ passkey: String, baseURL: String) async throws -> String {
        let payload = try JSONSerialization.data(withJSONObject: ["passkey": passkey])
        let data = try await requestRaw(baseURL: baseURL, path: "/auth/login", method: "POST", body: payload, useAuth: false, timeout: 10)
        guard let obj = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let token = obj["token"] as? String, !token.isEmpty else {
            throw ServerClientError.decodingFailed
        }
        return token
    }

    private func fetchStatusAndProjects() async throws {
        let statusObj = try await requestJSON(path: "/api/status", method: "GET", body: nil, useAuth: true, timeout: 8)
        isConnected = true
        remoteOS = (statusObj["os"] as? String) ?? ""
        tunnelURL = (statusObj["tunnel_url"] as? String) ?? ""
        serverSummary = "\(connection.mode.title) · Connected"

        if let projectsObj = try? await requestJSON(path: "/api/projects", method: "GET", body: nil, useAuth: true, timeout: 8),
           let rawProjects = projectsObj["projects"] as? [[String: Any]] {
            var loadedProjects: [RemoteProject] = []
            var loadedChats: [ChatThreadSummary] = []

            for item in rawProjects {
                let name = (item["name"] as? String) ?? "Project"
                let path = (item["path"] as? String) ?? ""
                let threads = (item["threads"] as? [[String: Any]]) ?? []
                loadedProjects.append(
                    RemoteProject(
                        id: path.isEmpty ? name : path,
                        name: name,
                        path: path,
                        threadCount: threads.count
                    )
                )

                for t in threads {
                    let tid = (t["id"] as? String) ?? UUID().uuidString
                    let title = (t["title"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
                    loadedChats.append(
                        ChatThreadSummary(
                            id: tid,
                            title: (title?.isEmpty == false ? title! : "Untitled chat"),
                            projectName: name,
                            updatedLabel: "Remote",
                            messages: []
                        )
                    )
                }
            }

            projects = loadedProjects
            if selectedProjectPath.isEmpty, let first = loadedProjects.first {
                selectedProjectPath = first.path
            }
            if !loadedChats.isEmpty {
                chats = loadedChats
            }
        }
    }

    // MARK: - Chat Actions (Home & Crew)

    func startNewChat() {
        let id = "chat-\(Int(Date().timeIntervalSince1970))"
        let projectLabel = projects.first(where: { $0.path == selectedProjectPath })?.name ?? "vouy"
        let thread = ChatThreadSummary(
            id: id,
            title: "New chat",
            projectName: projectLabel,
            updatedLabel: "Now",
            messages: []
        )
        chats.insert(thread, at: 0)
        activeChatID = id
        homeMessages = []
        selectedTab = .home
        isDrawerOpen = false
    }

    func selectChat(_ chat: ChatThreadSummary) {
        activeChatID = chat.id
        homeMessages = chat.messages
        selectedTab = .home
        isDrawerOpen = false
    }

    func sendHomeMessage(_ rawText: String) async {
        let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !isSendingHome else { return }

        let userMessage = ChatMessage(role: .user, text: trimmed)
        homeMessages.append(userMessage)
        syncActiveChatMessages()

        let pendingID = UUID()
        homeMessages.append(
            ChatMessage(id: pendingID, role: .assistant, text: "Thinking…", meta: "Vouy", isPending: true)
        )
        isSendingHome = true

        defer { isSendingHome = false }

        do {
            let reply = try await dispatchRemotePrompt(trimmed, targetProjectPath: selectedProjectPath)
            replaceMessage(id: pendingID, in: &homeMessages, text: reply, meta: "Vouy")
        } catch {
            replaceMessage(id: pendingID, in: &homeMessages, text: error.localizedDescription, meta: "Connection")
        }

        syncActiveChatMessages(firstUserTitle: trimmed)
    }

    func sendCrewMessage(_ rawText: String) async {
        let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !isSendingCrew else { return }

        let mate = crewMates.first(where: { $0.id == selectedCrewMateID }) ?? crewMates[0]
        let userMessage = ChatMessage(role: .user, text: trimmed)
        crewMessages.append(userMessage)

        let pendingID = UUID()
        crewMessages.append(
            ChatMessage(id: pendingID, role: .assistant, text: "Thinking…", meta: mate.name, isPending: true)
        )
        isSendingCrew = true

        defer { isSendingCrew = false }

        let crewPrompt = selectedCrewMateID == "all"
            ? "[Crew] \(trimmed)"
            : "[Crew · \(mate.name)] \(trimmed)"

        do {
            let reply = try await dispatchRemotePrompt(crewPrompt, targetProjectPath: selectedProjectPath)
            replaceMessage(id: pendingID, in: &crewMessages, text: reply, meta: mate.name)
        } catch {
            replaceMessage(id: pendingID, in: &crewMessages, text: error.localizedDescription, meta: mate.name)
        }
    }

    func triggerTide(name: String, prompt: String = "") async -> String {
        guard connection.isConfigured else {
            return "Connect to your desktop Vouy server in More -> Connect first."
        }
        do {
            let body = try JSONSerialization.data(withJSONObject: [
                "name": name,
                "prompt": prompt
            ])
            let obj = try await requestJSON(path: "/api/tides/trigger", method: "POST", body: body, useAuth: true, timeout: 60)
            return (obj["reply"] as? String) ?? "Triggered \(name)."
        } catch {
            return error.localizedDescription
        }
    }

    private func dispatchRemotePrompt(_ prompt: String, targetProjectPath: String) async throws -> String {
        guard connection.isConfigured else {
            throw ServerClientError.notConfigured
        }

        var payload: [String: Any] = ["prompt": prompt]
        if !targetProjectPath.isEmpty {
            payload["cwd"] = targetProjectPath
        }
        let body = try JSONSerialization.data(withJSONObject: payload)

        do {
            let obj = try await requestJSON(path: "/api/task", method: "POST", body: body, useAuth: true, timeout: 90)
            if let reply = obj["reply"] as? String, !reply.isEmpty {
                return reply
            }
            if let msg = obj["message"] as? String, !msg.isEmpty {
                return msg
            }
            return "Completed."
        } catch ServerClientError.httpStatus(404, _) {
            let chatPayload: [String: Any] = ["message": prompt, "project": targetProjectPath]
            let chatBody = try JSONSerialization.data(withJSONObject: chatPayload)
            let obj = try await requestJSON(path: "/api/chat", method: "POST", body: chatBody, useAuth: true, timeout: 90)
            return (obj["reply"] as? String) ?? (obj["message"] as? String) ?? "Completed."
        }
    }

    private func replaceMessage(id: UUID, in list: inout [ChatMessage], text: String, meta: String) {
        if let idx = list.firstIndex(where: { $0.id == id }) {
            list[idx].text = text
            list[idx].meta = meta
            list[idx].isPending = false
            list[idx].timestamp = Date()
        }
    }

    private func syncActiveChatMessages(firstUserTitle: String? = nil) {
        if let idx = chats.firstIndex(where: { $0.id == activeChatID }) {
            chats[idx].messages = homeMessages
            chats[idx].updatedLabel = "Now"
            if let title = firstUserTitle, chats[idx].title == "New chat" || chats[idx].title == "Desktop workspace check" {
                chats[idx].title = String(title.prefix(42))
            }
        } else if let title = firstUserTitle {
            let created = ChatThreadSummary(
                id: UUID().uuidString,
                title: String(title.prefix(42)),
                projectName: projects.first(where: { $0.path == selectedProjectPath })?.name ?? "vouy",
                updatedLabel: "Now",
                messages: homeMessages
            )
            chats.insert(created, at: 0)
            activeChatID = created.id
        }
    }

    // MARK: - HTTP Helpers

    private func requestJSON(
        path: String,
        method: String,
        body: Data?,
        useAuth: Bool,
        timeout: TimeInterval
    ) async throws -> [String: Any] {
        let data = try await requestRaw(
            baseURL: connection.normalizedBaseURL,
            path: path,
            method: method,
            body: body,
            useAuth: useAuth,
            timeout: timeout
        )
        guard let obj = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw ServerClientError.decodingFailed
        }
        return obj
    }

    private func requestRaw(
        baseURL: String,
        path: String,
        method: String,
        body: Data?,
        useAuth: Bool,
        timeout: TimeInterval
    ) async throws -> Data {
        guard !baseURL.isEmpty, let url = URL(string: "\(baseURL)\(path)") else {
            throw ServerClientError.invalidURL
        }

        var req = URLRequest(url: url, timeoutInterval: timeout)
        req.httpMethod = method
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        if body != nil {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = body
        }
        if useAuth && !connection.token.isEmpty {
            req.setValue("Bearer \(connection.token)", forHTTPHeaderField: "Authorization")
        }

        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse else {
            throw ServerClientError.decodingFailed
        }

        if !(200..<300).contains(http.statusCode) {
            let errObj = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])
            let msg = (errObj?["error"] as? String) ?? (errObj?["message"] as? String) ?? ""
            throw ServerClientError.httpStatus(http.statusCode, msg)
        }

        return data
    }
}
