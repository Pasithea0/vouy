import SwiftUI

struct HomeView: View {
    @ObservedObject var store: VouyStore
    let palette: VouyPalette
    let onOpenDrawer: () -> Void
    let onOpenVoice: () -> Void
    let onOpenPairing: () -> Void

    @State private var draft: String = ""
    @State private var showQuickActions: Bool = false

    private var greetingText: String {
        let hour = Calendar.current.component(.hour, from: Date())
        switch hour {
        case 5..<12: return "Good morning"
        case 12..<17: return "Good afternoon"
        default: return "Good evening"
        }
    }

    private var suggestionTitle: String {
        if let first = store.projects.first {
            return "Continue in \(first.name)"
        }
        return store.connection.isConfigured
            ? "Check desktop workspace status"
            : "Pair with your desktop Vouy"
    }

    private var suggestionSubtitle: String {
        if let first = store.projects.first {
            return "\(first.threadCount) recent threads on your desktop"
        }
        return store.connection.isConfigured
            ? "Ask anything across your remote projects and tools"
            : "Tap to scan a QR code or enter your server URL"
    }

    var body: some View {
        ZStack {
            AnimatedSkyWash(palette: palette)

            VStack(spacing: 0) {
                topBar

                if store.homeMessages.isEmpty {
                    emptyGreetingState
                } else {
                    messagesScroll
                }

                composerPill
                    .padding(.horizontal, 16)
                    .padding(.bottom, 86) // clearance for floating tab bar
            }
        }
        .confirmationDialog("Add to prompt", isPresented: $showQuickActions, titleVisibility: .visible) {
            Button("Attach workspace context") {
                if let project = store.projects.first(where: { $0.path == store.selectedProjectPath }) ?? store.projects.first {
                    draft = "@\(project.name) " + draft
                }
            }
            Button("Open Crew") {
                store.selectedTab = .crew
            }
            Button("Connect desktop server") {
                onOpenPairing()
            }
            Button("Cancel", role: .cancel) {}
        }
    }

    private var topBar: some View {
        HStack {
            Button(action: onOpenDrawer) {
                Image(systemName: "line.3.horizontal")
                    .font(.system(size: 16, weight: .medium))
                    .foregroundStyle(palette.text)
                    .frame(width: 42, height: 38)
                    .background(palette.surface.opacity(0.86), in: Capsule())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open Chats drawer")

            Spacer()

            Button(action: onOpenVoice) {
                HStack(spacing: 6) {
                    Image(systemName: "waveform")
                        .font(.system(size: 14, weight: .medium))
                    Text("Voice")
                        .font(.subheadline.weight(.medium))
                }
                .foregroundStyle(palette.text)
                .padding(.horizontal, 14)
                .frame(height: 38)
                .background(palette.surface.opacity(0.86), in: Capsule())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open Voice")
        }
        .padding(.horizontal, 16)
        .padding(.top, 10)
        .padding(.bottom, 8)
    }

    private var emptyGreetingState: some View {
        VStack(alignment: .leading, spacing: 20) {
            Spacer()

            VStack(alignment: .leading, spacing: 8) {
                Text(greetingText)
                    .font(.system(size: 32, weight: .semibold, design: .default))
                    .tracking(-0.6)
                    .foregroundStyle(palette.text)

                Text(store.connection.isConfigured
                     ? "Connected to \(store.connection.mode.title)"
                     : "Ready when you are")
                    .font(.body)
                    .foregroundStyle(palette.muted)
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            Button {
                if store.connection.isConfigured {
                    let prompt = store.projects.first.map { "Summarize the latest state in @\($0.name)" }
                        ?? "Show current desktop workspace status"
                    Task { await store.sendHomeMessage(prompt) }
                } else {
                    onOpenPairing()
                }
            } label: {
                HStack(spacing: 14) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(suggestionTitle)
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(palette.text)
                        Text(suggestionSubtitle)
                            .font(.footnote)
                            .foregroundStyle(palette.muted)
                            .lineLimit(2)
                    }
                    Spacer()
                    Image(systemName: "arrow.up.right")
                        .font(.system(size: 14, weight: .medium))
                        .foregroundStyle(palette.muted)
                }
                .padding(18)
                .background(palette.surface.opacity(0.88), in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))
            }
            .buttonStyle(.plain)

            Spacer()
            Spacer()
        }
        .padding(.horizontal, 20)
    }

    private var messagesScroll: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 12) {
                    ForEach(store.homeMessages) { msg in
                        MessageBubble(message: msg, palette: palette)
                            .id(msg.id)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
            }
            .onChange(of: store.homeMessages.count) { _, _ in
                if let last = store.homeMessages.last {
                    withAnimation(.easeOut(duration: 0.2)) {
                        proxy.scrollTo(last.id, anchor: .bottom)
                    }
                }
            }
        }
    }

    private var composerPill: some View {
        let canSend = !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !store.isSendingHome

        return HStack(spacing: 8) {
            Button {
                showQuickActions = true
            } label: {
                Image(systemName: "plus")
                    .font(.system(size: 16, weight: .medium))
                    .foregroundStyle(palette.soft)
                    .frame(width: 34, height: 34)
                    .background(palette.hover, in: Circle())
            }
            .buttonStyle(.plain)

            TextField("Ask anything", text: $draft, axis: .vertical)
                .lineLimit(1...5)
                .font(.body)
                .foregroundStyle(palette.text)
                .submitLabel(.send)
                .onSubmit {
                    submitDraft()
                }

            Button {
                if canSend {
                    submitDraft()
                } else {
                    onOpenVoice()
                }
            } label: {
                Image(systemName: canSend ? "arrow.up" : "mic")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(canSend ? palette.onAccent : palette.soft)
                    .frame(width: 34, height: 34)
                    .background(canSend ? palette.accent : palette.hover, in: Circle())
            }
            .buttonStyle(.plain)
            .disabled(store.isSendingHome)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background(palette.composer, in: RoundedRectangle(cornerRadius: 26, style: .continuous))
    }

    private func submitDraft() {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !store.isSendingHome else { return }
        draft = ""
        Task {
            await store.sendHomeMessage(text)
        }
    }
}

struct MessageBubble: View {
    let message: ChatMessage
    let palette: VouyPalette

    var body: some View {
        HStack {
            if message.role == .user {
                Spacer(minLength: 48)
                Text(message.text)
                    .font(.body)
                    .foregroundStyle(palette.onAccent)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 12)
                    .background(palette.accent, in: RoundedRectangle(cornerRadius: VouyRadius.bubble, style: .continuous))
            } else {
                VStack(alignment: .leading, spacing: 5) {
                    if let meta = message.meta, !meta.isEmpty {
                        Text(meta)
                            .font(.caption.weight(.medium))
                            .foregroundStyle(palette.muted)
                    }
                    Text(message.text)
                        .font(.body)
                        .foregroundStyle(message.isPending ? palette.muted : palette.text)
                        .textSelection(.enabled)
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 13)
                .background(palette.bubble, in: RoundedRectangle(cornerRadius: VouyRadius.bubble, style: .continuous))
                Spacer(minLength: 36)
            }
        }
    }
}
