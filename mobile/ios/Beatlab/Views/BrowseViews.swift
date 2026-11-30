import SwiftUI

struct HomeView: View {
    @EnvironmentObject var api: API

    var body: some View {
        Loader(load: { try await api.home() }) { h in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    CollectionShelf(title: "Mixed for you", items: h.mixedForYou)
                    TrackSection(title: "Quick picks", tracks: h.quickPicks, limit: 8)
                    CollectionShelf(title: "Made for you", items: h.madeForYou)
                    TrackSection(title: "Recently played", tracks: h.recent, limit: 6)
                    CollectionShelf(title: "Popular albums", items: h.albums)
                    TrackSection(title: "Trending", tracks: h.trending, limit: 10)
                    CollectionShelf(title: "Artists", items: h.artists)
                }
                .padding(.bottom, 24)
            }
        }
        .navigationTitle("Home")
        .navigationDestination(for: BeatCollection.self) { CollectionView(collection: $0) }
        .background(appBackground.ignoresSafeArea())
    }
}

struct SearchView: View {
    @EnvironmentObject var api: API
    @State private var query = ""
    @State private var results: SearchData?
    @State private var loading = false

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                if loading && results == nil { ProgressView().frame(maxWidth: .infinity).padding(40) }
                if let r = results {
                    TrackSection(title: "Songs", tracks: r.tracks)
                    CollectionShelf(title: "Artists", items: r.artists)
                    CollectionShelf(title: "Albums", items: r.albums)
                    if r.tracks.isEmpty && r.albums.isEmpty && r.artists.isEmpty {
                        Text("No results").foregroundColor(muted).padding()
                    }
                }
            }
            .padding(.bottom, 24)
        }
        .searchable(text: $query, prompt: "Songs, artists, albums")
        .task(id: query) {
            let q = query.trimmingCharacters(in: .whitespaces)
            guard q.count >= 2 else { results = nil; return }
            try? await Task.sleep(nanoseconds: 350_000_000) // debounce typing
            guard !Task.isCancelled else { return }
            loading = true
            results = try? await api.search(q)
            loading = false
        }
        .navigationTitle("Search")
        .navigationDestination(for: BeatCollection.self) { CollectionView(collection: $0) }
        .background(appBackground.ignoresSafeArea())
    }
}

struct LibraryView: View {
    @EnvironmentObject var api: API
    @EnvironmentObject var player: Player

    var body: some View {
        Loader(load: { try await api.library() }) { l in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    CollectionShelf(title: "Playlists", items: l.playlists)
                    CollectionShelf(title: "Albums", items: l.albums)
                    CollectionShelf(title: "Artists", items: l.artists)
                    HStack {
                        SectionTitle("Liked songs")
                        Spacer()
                        if !l.liked.isEmpty {
                            Button { player.play(l.liked, shuffle: true) } label: { Image(systemName: "shuffle") }
                                .padding(.horizontal).padding(.top, 20)
                        }
                    }
                    if l.liked.isEmpty {
                        Text("Songs you like appear here.").foregroundColor(muted).padding(.horizontal)
                    }
                    ForEach(Array(l.liked.enumerated()), id: \.offset) { i, t in
                        TrackRow(track: t).padding(.horizontal).padding(.vertical, 6)
                            .onTapGesture { player.play(l.liked, startAt: i) }
                    }
                }
                .padding(.bottom, 24)
            }
        }
        .navigationTitle("Library")
        .navigationDestination(for: BeatCollection.self) { CollectionView(collection: $0) }
        .toolbar {
            Button("Sign out") {
                player.stop()
                Task { await api.signOut() }
            }
            .foregroundColor(muted)
        }
        .background(appBackground.ignoresSafeArea())
    }
}

struct CollectionView: View {
    @EnvironmentObject var api: API
    @EnvironmentObject var player: Player
    let collection: BeatCollection

    var body: some View {
        Loader(load: { try await api.collection(collection) }) { list in
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    HStack { Spacer(); Cover(url: API.absolute(list.coverUrl) ?? collection.coverURL, size: 220, round: collection.kind == .artist); Spacer() }
                    Text(list.title.isEmpty ? collection.title : list.title)
                        .font(.title.weight(.black)).padding(.horizontal).padding(.top, 18)
                    Text(list.subtitle.isEmpty ? collection.subtitle : list.subtitle)
                        .foregroundColor(muted).padding(.horizontal)
                    HStack(spacing: 12) {
                        Button { player.play(list.tracks) } label: {
                            Label("Play", systemImage: "play.fill").bold()
                                .padding(.horizontal, 20).padding(.vertical, 10)
                                .background(accent).foregroundColor(.black).clipShape(Capsule())
                        }
                        Button { player.play(list.tracks, shuffle: true) } label: {
                            Label("Shuffle", systemImage: "shuffle")
                                .padding(.horizontal, 20).padding(.vertical, 10)
                                .overlay(Capsule().stroke(muted))
                        }
                    }
                    .disabled(list.tracks.isEmpty)
                    .padding()
                    ForEach(Array(list.tracks.enumerated()), id: \.offset) { i, t in
                        TrackRow(track: t).padding(.horizontal).padding(.vertical, 6)
                            .onTapGesture { player.play(list.tracks, startAt: i) }
                    }
                }
                .padding(.bottom, 24)
            }
        }
        .navigationBarTitleDisplayMode(.inline)
        .background(appBackground.ignoresSafeArea())
    }
}
