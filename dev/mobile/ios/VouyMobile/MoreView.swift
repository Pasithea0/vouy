import SwiftUI

struct MoreView: View {
    @ObservedObject var store: VouyStore
    let palette: VouyPalette
    let onOpenDrawer: () -> Void
    let onOpenPairing: () -> Void
    let onOpenVoice: () -> Void

    @State private var searchText: String = ""

    private let columns = [
        GridItem(.flexible(), spacing: 12),
        GridItem(.flexible(), spacing: 12)
    ]

    private var filteredTiles: [MoreTileItem] {
        let q = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return MoreTileItem.allTiles }
        return MoreTileItem.allTiles.filter {
            $0.title.lowercased().contains(q) || $0.subtitle.lowercased().contains(q)
        }
    }

    var body: some View {
        ZStack {
            palette.canvas.ignoresSafeArea()

            VStack(spacing: 0) {
                header

                ScrollView {
                    LazyVGrid(columns: columns, spacing: 12) {
                        ForEach(filteredTiles) { tile in
                            Button {
                                handleTileTap(tile)
                            } label: {
                                VStack(alignment: .leading, spacing: 12) {
                                    Image(systemName: tile.systemImage)
                                        .font(.system(size: 20, weight: .medium))
                                        .foregroundStyle(palette.text)
                                        .frame(width: 38, height: 38)
                                        .background(palette.field, in: RoundedRectangle(cornerRadius: 12, style: .continuous))

                                    VStack(alignment: .leading, spacing: 3) {
                                        Text(tile.title)
                                            .font(.subheadline.weight(.semibold))
                                            .foregroundStyle(palette.text)
                                        Text(subtitle(for: tile))
                                            .font(.caption)
                                            .foregroundStyle(palette.muted)
                                            .lineLimit(1)
                                    }
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(16)
                                .background(palette.surface, in: RoundedRectangle(cornerRadius: VouyRadius.tile, style: .continuous))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 8)
                    .padding(.bottom, 16)
                }

                bottomSearchPill
                    .padding(.horizontal, 16)
                    .padding(.bottom, 86) // clearance for floating tab bar
            }
        }
        .sheet(item: $store.activeMoreDestination) { destination in
            MoreDestinationSheet(
                destination: destination,
                store: store,
                palette: palette,
                onOpenPairing: {
                    store.activeMoreDestination = nil
                    onOpenPairing()
                }
            )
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

            Text("More")
                .font(.title3.weight(.semibold))
                .foregroundStyle(palette.text)

            Spacer()
        }
        .padding(.horizontal, 16)
        .padding(.top, 10)
        .padding(.bottom, 8)
    }

    private var bottomSearchPill: some View {
        HStack(spacing: 10) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 15, weight: .medium))
                .foregroundStyle(palette.muted)

            TextField("Search", text: $searchText)
                .font(.body)
                .foregroundStyle(palette.text)

            if !searchText.isEmpty {
                Button {
                    searchText = ""
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(palette.muted)
                        .frame(width: 24, height: 24)
                        .background(palette.hover, in: Circle())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(palette.composer, in: Capsule())
    }

    private func subtitle(for tile: MoreTileItem) -> String {
        switch tile.id {
        case .projects:
            return store.projects.isEmpty ? tile.subtitle : "\(store.projects.count) synced"
        case .connect:
            return store.connection.isConfigured ? store.connection.mode.title : "Pair with desktop"
        case .customize:
            return store.preset.label
        default:
            return tile.subtitle
        }
    }

    private func handleTileTap(_ tile: MoreTileItem) {
        switch tile.id {
        case .crew:
            store.selectedTab = .crew
        case .connect:
            onOpenPairing()
        case .voice:
            onOpenVoice()
        default:
            store.activeMoreDestination = tile.id
        }
    }
}

extension MoreTileItem.Destination: Identifiable {
    var id: String { rawValue }
}

private struct MoreDestinationSheet: View {
    let destination: MoreTileItem.Destination
    @ObservedObject var store: VouyStore
    let palette: VouyPalette
    let onOpenPairing: () -> Void
    @Environment(\.dismiss) private var dismiss

    @State private var tideName: String = ""
    @State private var tidePrompt: String = ""
    @State private var tideOutput: String = ""
    @State private var isRunningTide: Bool = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                HStack {
                    Text(title)
                        .font(.title2.weight(.semibold))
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

                content
            }
            .padding(20)
        }
        .background(palette.canvas.ignoresSafeArea())
    }

    private var title: String {
        MoreTileItem.allTiles.first(where: { $0.id == destination })?.title ?? "Details"
    }

    @ViewBuilder
    private var content: some View {
        switch destination {
        case .projects:
            if store.projects.isEmpty {
                emptyNotice("Connect to your desktop server to browse remote projects.")
            } else {
                ForEach(store.projects) { project in
                    let active = project.path == store.selectedProjectPath
                    Button {
                        store.selectedProjectPath = project.path
                        dismiss()
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(project.name)
                                    .font(.subheadline.weight(.semibold))
                                    .foregroundStyle(palette.text)
                                Text(project.path)
                                    .font(.caption)
                                    .foregroundStyle(palette.muted)
                                    .lineLimit(1)
                            }
                            Spacer()
                            if active {
                                Text("Active")
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(palette.onAccent)
                                    .padding(.horizontal, 10)
                                    .padding(.vertical, 5)
                                    .background(palette.accent, in: Capsule())
                            }
                        }
                        .padding(16)
                        .background(palette.surface, in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))
                    }
                    .buttonStyle(.plain)
                }
            }

        case .scheduled:
            Text("Trigger a Tide or scheduled prompt on your desktop Vouy host.")
                .font(.subheadline)
                .foregroundStyle(palette.muted)

            TextField("Tide name (optional)", text: $tideName)
                .padding(.horizontal, 16)
                .padding(.vertical, 14)
                .background(palette.field, in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))
                .foregroundStyle(palette.text)

            TextField("Prompt override or instruction", text: $tidePrompt, axis: .vertical)
                .lineLimit(2...5)
                .padding(.horizontal, 16)
                .padding(.vertical, 14)
                .background(palette.field, in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))
                .foregroundStyle(palette.text)

            Button {
                Task {
                    isRunningTide = true
                    tideOutput = await store.triggerTide(name: tideName, prompt: tidePrompt)
                    isRunningTide = false
                }
            } label: {
                Text(isRunningTide ? "Running…" : "Trigger Tide")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(palette.onAccent)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 14)
                    .background(palette.accent, in: Capsule())
            }
            .buttonStyle(.plain)
            .disabled(isRunningTide)

            if !tideOutput.isEmpty {
                Text(tideOutput)
                    .font(.footnote)
                    .foregroundStyle(palette.text)
                    .padding(14)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(palette.surface, in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))
            }

        case .extensions:
            emptyNotice("Extensions execute on your paired desktop Vouy host. Connect or ask in Home to invoke installed tools.")

        case .customize:
            VStack(spacing: 10) {
                ForEach(VouyPreset.allCases) { preset in
                    let active = store.preset == preset
                    Button {
                        store.preset = preset
                    } label: {
                        HStack {
                            Text(preset.label)
                                .font(.subheadline.weight(.medium))
                                .foregroundStyle(palette.text)
                            Spacer()
                            if active {
                                Image(systemName: "checkmark")
                                    .font(.system(size: 13, weight: .semibold))
                                    .foregroundStyle(palette.text)
                            }
                        }
                        .padding(16)
                        .background(active ? palette.selected : palette.surface, in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))
                    }
                    .buttonStyle(.plain)
                }
            }

        case .settings:
            VStack(alignment: .leading, spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Remote Host")
                        .font(.caption.weight(.medium))
                        .foregroundStyle(palette.muted)
                    Text(store.connection.isConfigured ? store.connection.normalizedBaseURL : "No server configured")
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(palette.text)
                    Text(store.serverSummary)
                        .font(.caption)
                        .foregroundStyle(palette.muted)
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(palette.surface, in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))

                Button(action: onOpenPairing) {
                    Text("Manage Connection & QR Sign-In")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(palette.onAccent)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 14)
                        .background(palette.accent, in: Capsule())
                }
                .buttonStyle(.plain)
            }

        default:
            EmptyView()
        }
    }

    private func emptyNotice(_ text: String) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(text)
                .font(.subheadline)
                .foregroundStyle(palette.muted)
            Button(action: onOpenPairing) {
                Text("Open Connection")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(palette.onAccent)
                    .padding(.horizontal, 18)
                    .padding(.vertical, 12)
                    .background(palette.accent, in: Capsule())
            }
            .buttonStyle(.plain)
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.surface, in: RoundedRectangle(cornerRadius: VouyRadius.card, style: .continuous))
    }
}
