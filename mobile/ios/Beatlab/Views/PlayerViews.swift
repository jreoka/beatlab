import SwiftUI

struct MiniPlayer: View {
    @EnvironmentObject var player: Player

    var body: some View {
        if let t = player.current {
            VStack(spacing: 0) {
                HStack(spacing: 10) {
                    Cover(url: t.coverURL, size: 42)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(t.title).font(.subheadline.weight(.semibold)).lineLimit(1)
                        Text(t.artist).font(.caption).foregroundColor(muted).lineLimit(1)
                    }
                    Spacer()
                    Button { player.toggle() } label: {
                        Image(systemName: player.isPlaying ? "pause.fill" : "play.fill").font(.title3)
                    }
                    .foregroundColor(.white)
                    Button { player.next() } label: { Image(systemName: "forward.fill").font(.title3) }
                        .foregroundColor(.white).disabled(!player.hasNext)
                }
                .padding(.horizontal, 12).padding(.vertical, 8)
                GeometryReader { g in
                    Rectangle().fill(accent)
                        .frame(width: player.duration > 0 ? g.size.width * min(1, player.position / player.duration) : 0)
                }
                .frame(height: 2)
            }
            .background(Color(white: 0.12))
            .contentShape(Rectangle())
        }
    }
}

struct NowPlayingView: View {
    @EnvironmentObject var player: Player
    @Environment(\.dismiss) private var dismiss
    @State private var scrub: Double?

    var body: some View {
        VStack(spacing: 20) {
            Capsule().fill(muted).frame(width: 40, height: 5).padding(.top, 8)
            if let t = player.current {
                Spacer(minLength: 0)
                AsyncImage(url: t.coverURL) { phase in
                    if let img = phase.image { img.resizable().scaledToFill() } else { Color.white.opacity(0.08) }
                }
                .aspectRatio(1, contentMode: .fit)
                .clipShape(RoundedRectangle(cornerRadius: 10))
                HStack {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(t.title).font(.title2.bold()).lineLimit(1)
                        Text(t.artist).foregroundColor(muted).lineLimit(1)
                    }
                    Spacer()
                    Button { player.toggleStar() } label: {
                        Image(systemName: t.isStarred ? "heart.fill" : "heart").font(.title2)
                            .foregroundColor(t.isStarred ? accent : .white)
                    }
                }
                VStack(spacing: 4) {
                    Slider(value: Binding(
                        get: { scrub ?? player.position },
                        set: { scrub = $0 }
                    ), in: 0...max(player.duration, 1)) { editing in
                        if !editing, let s = scrub { player.seek(to: s); scrub = nil }
                    }
                    HStack {
                        Text(formatTime(scrub ?? player.position))
                        Spacer()
                        Text(formatTime(player.duration))
                    }
                    .font(.caption).foregroundColor(muted)
                }
                HStack(spacing: 44) {
                    Button { player.previous() } label: { Image(systemName: "backward.fill").font(.largeTitle) }
                    Button { player.toggle() } label: {
                        Image(systemName: player.isPlaying ? "pause.circle.fill" : "play.circle.fill")
                            .font(.system(size: 76))
                    }
                    Button { player.next() } label: { Image(systemName: "forward.fill").font(.largeTitle) }
                        .disabled(!player.hasNext)
                }
                .foregroundColor(.white)
                Spacer(minLength: 0)
            } else {
                Spacer()
                Text("Nothing playing").foregroundColor(muted)
                Spacer()
            }
        }
        .padding(24)
        .background(
            LinearGradient(colors: [Color(red: 0.11, green: 0.16, blue: 0.13), appBackground], startPoint: .top, endPoint: .bottom)
                .ignoresSafeArea()
        )
    }
}
