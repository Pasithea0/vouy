import SwiftUI

struct CrewView: View {
    @ObservedObject var store: VouyStore
    let palette: VouyPalette
    let onOpenDrawer: () -> Void
    let onOpenVoice: () -> Void

    @State private var draft: String = ""

    var body: some View {
        ZStack {
            palette.canvas.ignoresSafeArea()

            VStack(spacing: 0) {
                header

                mateFilterBar

                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: 12) {
                            ForEach(store.crewMessages) { msg in
                                MessageBubble(message: msg, palette: palette)
                                    .id(msg.id)
                            }
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 12)
                    }
                    .onChange(of: store.crewMessages.count) { _, _ in
                        if let last = store.crewMessages.last {
                            withAnimation(.easeOut(duration: 0.2)) {
                                proxy.scrollTo(last.id, anchor: .bottom)
                            }
                        }
                    }
                }

                crewComposer
                    .padding(.horizontal, 16)
                    .padding(.bottom, 86) // clearance for floating tab bar
            }
        }
    }

    private var header: some View {
        HStack(spacing: 12) {
            Button(action: onOpenDrawer) {
                Image(systemName: "line.3.horizontal")
                    .font(.system(size: 16, weight: .medium))
                    .foregroundStyle(palette.text)
                    .frame(width: 42, height: 38)
                    .background(palette.surface, in: Capsule())
            }
            .buttonStyle(.plain)

            VStack(alignment: .leading, spacing: 1) {
                Text("Crew")
                    .font(.headline)
                    .foregroundStyle(palette.text)
                Text(store.connection.isConfigured ? store.serverSummary : "Desktop team room")
                    .font(.caption)
                    .foregroundStyle(palette.muted)
            }

            Spacer()

            Button(action: onOpenVoice) {
                Image(systemName: "waveform")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(palette.text)
                    .frame(width: 38, height: 38)
                    .background(palette.surface, in: Circle())
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 16)
        .padding(.top, 10)
        .padding(.bottom, 8)
    }

    private var mateFilterBar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(store.crewMates) { mate in
                    let active = store.selectedCrewMateID == mate.id
                    Button {
                        store.selectedCrewMateID = mate.id
                    } label: {
                        Text(mate.name)
                            .font(.subheadline.weight(.medium))
                            .foregroundStyle(active ? palette.onAccent : palette.soft)
                            .padding(.horizontal, 14)
                            .padding(.vertical, 8)
                            .background(active ? palette.accent : palette.surface, in: Capsule())
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 6)
        }
    }

    private var crewComposer: some View {
        let canSend = !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !store.isSendingCrew

        return HStack(spacing: 8) {
            TextField("Message Crew", text: $draft, axis: .vertical)
                .lineLimit(1...5)
                .font(.body)
                .foregroundStyle(palette.text)
                .padding(.leading, 8)
                .submitLabel(.send)
                .onSubmit {
                    submitCrewDraft()
                }

            Button {
                submitCrewDraft()
            } label: {
                Image(systemName: "arrow.up")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(canSend ? palette.onAccent : palette.muted)
                    .frame(width: 34, height: 34)
                    .background(canSend ? palette.accent : palette.hover, in: Circle())
            }
            .buttonStyle(.plain)
            .disabled(!canSend)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background(palette.composer, in: RoundedRectangle(cornerRadius: 26, style: .continuous))
    }

    private func submitCrewDraft() {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !store.isSendingCrew else { return }
        draft = ""
        Task {
            await store.sendCrewMessage(text)
        }
    }
}
