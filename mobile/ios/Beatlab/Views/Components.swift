import SwiftUI

struct Cover: View {
    let url: URL?
    var size: CGFloat
    var round = false

    var body: some View {
        AsyncImage(url: url) { phase in
            if let img = phase.image { img.resizable().scaledToFill() }
            else { Color.white.opacity(0.08) }
        }
        .frame(width: size, height: size)
        .clipShape(RoundedRectangle(cornerRadius: round ? size / 2 : 6))
    }
}

struct TrackRow: View {
    @EnvironmentObject var player: Player
    let track: Track

    var body: some View {
        HStack(spacing: 12) {
            Cover(url: track.coverURL, size: 48)
            VStack(alignment: .leading, spacing: 2) {
                Text(track.title).lineLimit(1)
                    .foregroundColor(player.current?.id == track.id ? accent : .white)
                Text(track.artist).lineLimit(1).font(.footnote).foregroundColor(muted)
            }
            Spacer()
            if track.duration > 0 {
                Text(formatTime(Double(track.duration))).font(.caption).foregroundColor(muted)
            }
        }
        .contentShape(Rectangle())
    }
}

struct CollectionCard: View {
    let item: BeatCollection

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Cover(url: item.coverURL, size: 148, round: item.kind == .artist)
            Text(item.title).font(.subheadline.weight(.semibold)).lineLimit(1)
            Text(item.subtitle).font(.caption).foregroundColor(muted).lineLimit(2)
        }
        .frame(width: 148, alignment: .leading)
    }
}

struct CollectionShelf: View {
    let title: String
    let items: [BeatCollection]

    var body: some View {
        if !items.isEmpty {
            VStack(alignment: .leading) {
                SectionTitle(title)
                ScrollView(.horizontal, showsIndicators: false) {
                    LazyHStack(alignment: .top, spacing: 14) {
                        ForEach(items) { c in
                            NavigationLink(value: c) { CollectionCard(item: c) }.buttonStyle(.plain)
                        }
                    }
                    .padding(.horizontal)
                }
            }
        }
    }
}

struct TrackSection: View {
    @EnvironmentObject var player: Player
    let title: String
    let tracks: [Track]
    var limit = Int.max

    var body: some View {
        if !tracks.isEmpty {
            VStack(alignment: .leading, spacing: 0) {
                SectionTitle(title)
                ForEach(Array(tracks.prefix(limit).enumerated()), id: \.offset) { i, t in
                    TrackRow(track: t)
                        .padding(.horizontal).padding(.vertical, 6)
                        .onTapGesture { player.play(tracks, startAt: i) }
                }
            }
        }
    }
}

struct SectionTitle: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View {
        Text(text).font(.title3.bold()).padding(.horizontal).padding(.top, 20).padding(.bottom, 8)
    }
}

/// Loads async data with loading / error / retry states.
struct Loader<T, Content: View>: View {
    let load: () async throws -> T
    @ViewBuilder let content: (T) -> Content
    @State private var data: T?
    @State private var error: String?

    var body: some View {
        Group {
            if let data {
                content(data)
            } else if let error {
                VStack(spacing: 12) {
                    Text(error).foregroundColor(muted)
                    Button("Retry") { Task { await run() } }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task { if data == nil { await run() } }
        .refreshable { await run() }
    }

    private func run() async {
        error = nil
        do { data = try await load() } catch { self.error = error.localizedDescription }
    }
}

func formatTime(_ seconds: Double) -> String {
    let s = max(0, Int(seconds.isFinite ? seconds : 0))
    return String(format: "%d:%02d", s / 60, s % 60)
}
