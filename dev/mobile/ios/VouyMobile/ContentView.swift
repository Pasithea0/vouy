import SwiftUI

struct ContentView: View {
    @ObservedObject var store: VouyStore
    @Environment(\.colorScheme) private var colorScheme
    @State private var showPairingSheet = false

    private var palette: VouyPalette {
        VouyPalette.resolve(colorScheme: colorScheme, preset: store.preset)
    }

    var body: some View {
        GeometryReader { geo in
            let drawerWidth = min(geo.size.width * 0.80, 316)

            ZStack(alignment: .leading) {
                mainStage
                    .offset(x: store.isDrawerOpen ? drawerWidth * 0.35 : 0)
                    .disabled(store.isDrawerOpen)

                if store.isDrawerOpen {
                    Color.black.opacity(palette.isDark ? 0.52 : 0.22)
                        .ignoresSafeArea()
                        .onTapGesture {
                            withAnimation(.spring(response: 0.28, dampingFraction: 0.9)) {
                                store.isDrawerOpen = false
                            }
                        }

                    DrawerView(
                        store: store,
                        palette: palette,
                        onClose: {
                            withAnimation(.spring(response: 0.28, dampingFraction: 0.9)) {
                                store.isDrawerOpen = false
                            }
                        },
                        onOpenSettings: {
                            store.selectedTab = .more
                            store.activeMoreDestination = .settings
                        }
                    )
                    .frame(width: drawerWidth)
                    .transition(.move(edge: .leading))
                }
            }
            .animation(.spring(response: 0.28, dampingFraction: 0.9), value: store.isDrawerOpen)
        }
        .sheet(isPresented: $showPairingSheet) {
            PairingView(store: store, palette: palette)
        }
        .sheet(isPresented: $store.showVoiceSheet) {
            VoicePromptSheet(store: store, palette: palette)
        }
    }

    private var mainStage: some View {
        ZStack(alignment: .bottom) {
            Group {
                switch store.selectedTab {
                case .home:
                    HomeView(
                        store: store,
                        palette: palette,
                        onOpenDrawer: openDrawer,
                        onOpenVoice: { store.showVoiceSheet = true },
                        onOpenPairing: { showPairingSheet = true }
                    )
                case .crew:
                    CrewView(
                        store: store,
                        palette: palette,
                        onOpenDrawer: openDrawer,
                        onOpenVoice: { store.showVoiceSheet = true }
                    )
                case .more:
                    MoreView(
                        store: store,
                        palette: palette,
                        onOpenDrawer: openDrawer,
                        onOpenPairing: { showPairingSheet = true },
                        onOpenVoice: { store.showVoiceSheet = true }
                    )
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            floatingTabBar
                .padding(.horizontal, 28)
                .padding(.bottom, 12)
        }
    }

    private var floatingTabBar: some View {
        HStack(spacing: 6) {
            ForEach(MainTab.allCases) { tab in
                let active = store.selectedTab == tab
                Button {
                    store.selectedTab = tab
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: tab.systemImage)
                            .font(.system(size: 15, weight: .medium))
                        Text(tab.title)
                            .font(.subheadline.weight(active ? .semibold : .medium))
                    }
                    .foregroundStyle(active ? palette.onAccent : palette.soft)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 11)
                    .background(active ? palette.accent : Color.clear, in: Capsule())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(5)
        .background(palette.surface.opacity(0.94), in: Capsule())
    }

    private func openDrawer() {
        withAnimation(.spring(response: 0.28, dampingFraction: 0.9)) {
            store.isDrawerOpen = true
        }
    }
}

private struct VoicePromptSheet: View {
    @ObservedObject var store: VouyStore
    let palette: VouyPalette
    @Environment(\.dismiss) private var dismiss
    @State private var spokenText: String = ""

    var body: some View {
        VStack(spacing: 20) {
            HStack {
                Text("Voice")
                    .font(.title3.weight(.semibold))
                    .foregroundStyle(palette.text)
                Spacer()
                Button {
                    dismiss()
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(palette.soft)
                        .frame(width: 34, height: 34)
                        .background(palette.surface, in: Circle())
                }
                .buttonStyle(.plain)
            }

            Spacer()

            Image(systemName: "waveform")
                .font(.system(size: 40, weight: .light))
                .foregroundStyle(palette.text)
                .frame(width: 88, height: 88)
                .background(palette.surface, in: Circle())

            Text("Dictate or type a quick voice prompt to send straight to your desktop Vouy session.")
                .font(.subheadline)
                .foregroundStyle(palette.muted)
                .multilineTextAlignment(.center)

            TextField("Speak or type prompt…", text: $spokenText, axis: .vertical)
                .lineLimit(2...4)
                .padding(.horizontal, 16)
                .padding(.vertical, 14)
                .background(palette.field, in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))
                .foregroundStyle(palette.text)

            Button {
                let text = spokenText.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !text.isEmpty else { return }
                dismiss()
                Task {
                    if store.selectedTab == .crew {
                        await store.sendCrewMessage(text)
                    } else {
                        store.selectedTab = .home
                        await store.sendHomeMessage(text)
                    }
                }
            } label: {
                Text("Send to Vouy")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(palette.onAccent)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 14)
                    .background(palette.accent, in: Capsule())
            }
            .buttonStyle(.plain)

            Spacer()
        }
        .padding(20)
        .background(palette.canvas.ignoresSafeArea())
    }
}
