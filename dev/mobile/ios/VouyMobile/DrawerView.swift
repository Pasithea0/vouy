import SwiftUI

struct DrawerView: View {
    @ObservedObject var store: VouyStore
    let palette: VouyPalette
    let onClose: () -> Void
    let onOpenSettings: () -> Void

    @State private var isSearching = false
    @State private var searchQuery = ""

    private var filteredChats: [ChatThreadSummary] {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return store.chats }
        return store.chats.filter {
            $0.title.lowercased().contains(q) || $0.projectName.lowercased().contains(q)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            navSection
                .padding(.horizontal, 14)
                .padding(.top, 16)
                .padding(.bottom, 12)

            Text("Chats")
                .font(.caption.weight(.semibold))
                .foregroundStyle(palette.muted)
                .padding(.horizontal, 20)
                .padding(.top, 8)
                .padding(.bottom, 8)

            if isSearching {
                TextField("Search chats", text: $searchQuery)
                    .font(.subheadline)
                    .foregroundStyle(palette.text)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .background(palette.field, in: Capsule())
                    .padding(.horizontal, 14)
                    .padding(.bottom, 8)
            }

            ScrollView {
                LazyVStack(spacing: 4) {
                    ForEach(filteredChats) { chat in
                        let isSelected = chat.id == store.activeChatID && store.selectedTab == .home
                        Button {
                            store.selectChat(chat)
                        } label: {
                            HStack(spacing: 10) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(chat.title)
                                        .font(.subheadline.weight(isSelected ? .semibold : .regular))
                                        .foregroundStyle(palette.text)
                                        .lineLimit(1)
                                    Text(chat.projectName)
                                        .font(.caption)
                                        .foregroundStyle(palette.muted)
                                        .lineLimit(1)
                                }
                                Spacer()
                                Text(chat.updatedLabel)
                                    .font(.caption2)
                                    .foregroundStyle(palette.faint)
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 11)
                            .background(
                                isSelected ? palette.selected : Color.clear,
                                in: RoundedRectangle(cornerRadius: 14, style: .continuous)
                            )
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 10)
            }

            bottomControls
                .padding(.horizontal, 14)
                .padding(.vertical, 14)
        }
        .frame(maxHeight: .infinity)
        .background(palette.canvas)
    }

    private var navSection: some View {
        VStack(spacing: 4) {
            ForEach(MainTab.allCases) { tab in
                let active = store.selectedTab == tab
                Button {
                    store.selectedTab = tab
                    onClose()
                } label: {
                    HStack(spacing: 12) {
                        Image(systemName: tab.systemImage)
                            .font(.system(size: 16, weight: .medium))
                            .frame(width: 22)
                        Text(tab.title)
                            .font(.body.weight(active ? .semibold : .medium))
                        Spacer()
                    }
                    .foregroundStyle(palette.text)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 12)
                    .background(
                        active ? palette.selected : Color.clear,
                        in: RoundedRectangle(cornerRadius: 14, style: .continuous)
                    )
                }
                .buttonStyle(.plain)
            }
        }
    }

    private var bottomControls: some View {
        HStack(spacing: 8) {
            Button {
                store.startNewChat()
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "plus")
                        .font(.system(size: 14, weight: .semibold))
                    Text("New")
                        .font(.subheadline.weight(.semibold))
                }
                .foregroundStyle(palette.onAccent)
                .padding(.horizontal, 18)
                .frame(height: 40)
                .background(palette.accent, in: Capsule())
            }
            .buttonStyle(.plain)

            Spacer()

            Button {
                withAnimation(.easeOut(duration: 0.18)) {
                    isSearching.toggle()
                    if !isSearching { searchQuery = "" }
                }
            } label: {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(palette.soft)
                    .frame(width: 40, height: 40)
                    .background(isSearching ? palette.selected : palette.surface, in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Search chats")

            Button {
                onClose()
                onOpenSettings()
            } label: {
                Image(systemName: "gearshape")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(palette.soft)
                    .frame(width: 40, height: 40)
                    .background(palette.surface, in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Settings")
        }
    }
}
