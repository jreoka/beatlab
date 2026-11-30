import Foundation

struct Track: Identifiable, Hashable {
    let id: String
    let title: String
    let artist: String
    let album: String
    let duration: Int
    let coverUrl: String
    /// The server's original WebTrack JSON, handed to the web player as-is.
    let json: String

    var coverURL: URL? { API.absolute(coverUrl) }
}

enum CollectionKind: String, Hashable { case playlist, album, artist }

/// Something that holds tracks: a playlist, mix, album or artist.
struct BeatCollection: Identifiable, Hashable {
    let kind: CollectionKind
    let id: String
    let title: String
    let subtitle: String
    let coverUrl: String

    var key: String { "\(kind.rawValue):\(id)" }
    var coverURL: URL? { API.absolute(coverUrl) }
}

struct HomeData {
    var quickPicks: [Track] = []
    var recent: [Track] = []
    var mixedForYou: [BeatCollection] = []
    var madeForYou: [BeatCollection] = []
    var trending: [Track] = []
    var albums: [BeatCollection] = []
    var artists: [BeatCollection] = []
}

struct LibraryData {
    var playlists: [BeatCollection] = []
    var liked: [Track] = []
    var recent: [Track] = []
    var albums: [BeatCollection] = []
    var artists: [BeatCollection] = []
}

struct SearchData {
    var tracks: [Track] = []
    var albums: [BeatCollection] = []
    var artists: [BeatCollection] = []
}

struct TrackList {
    var title: String
    var subtitle: String
    var coverUrl: String
    var tracks: [Track]
}

struct APIError: LocalizedError {
    let status: Int
    let message: String
    var errorDescription: String? { message }
}

/// Read-only client for the Beatlab web API, used for the CarPlay browse
/// screens. Auth is the web player's session token, copied by `WebBridge`.
@MainActor
final class API: ObservableObject {
    static let shared = API()

    nonisolated static let server: String = {
        let fromPlist = Bundle.main.object(forInfoDictionaryKey: "BeatlabServerURL") as? String ?? ""
        return fromPlist.isEmpty ? "https://beatlab.dill.moe" : fromPlist
    }()

    @Published private(set) var token: String? = UserDefaults.standard.string(forKey: "beatlab_token")

    var isSignedIn: Bool { !(token ?? "").isEmpty }

    func setToken(_ value: String?) {
        token = value
        UserDefaults.standard.set(value, forKey: "beatlab_token")
    }

    nonisolated static func absolute(_ path: String) -> URL? {
        if path.isEmpty { return nil }
        return URL(string: path.hasPrefix("http") ? path : server + path)
    }

    private func escape(_ s: String) -> String {
        s.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(CharacterSet(charactersIn: "-._~"))) ?? s
    }

    // MARK: HTTP

    private func call(_ path: String) async throws -> [String: Any] {
        guard let url = URL(string: API.server + path) else { throw APIError(status: 0, message: "Bad URL") }
        var req = URLRequest(url: url)
        req.timeoutInterval = 30
        if let token, !token.isEmpty { req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] ?? [:]
        if !(200..<300).contains(status) {
            throw APIError(status: status, message: (json["error"] as? String) ?? "Request failed (\(status))")
        }
        return json
    }

    // MARK: Browse

    func home() async throws -> HomeData {
        let j = try await call("/api/web/home")
        return HomeData(
            quickPicks: tracks(j["quickPicks"]),
            recent: tracks(j["recent"]),
            mixedForYou: mixes(j["mixedForYou"]),
            madeForYou: playlists(j["madeForYou"]),
            trending: tracks(j["trending"]),
            albums: albums(j["albums"]),
            artists: artists(j["artists"])
        )
    }

    func library() async throws -> LibraryData {
        let j = try await call("/api/web/library")
        return LibraryData(
            playlists: playlists(j["playlists"]),
            liked: tracks(j["likedTracks"]),
            recent: tracks(j["recentTracks"]),
            albums: albums(j["savedAlbums"]),
            artists: artists(j["followedArtists"])
        )
    }

    func search(_ q: String) async throws -> SearchData {
        let j = try await call("/api/web/search?q=" + escape(q))
        return SearchData(tracks: tracks(j["tracks"]), albums: albums(j["albums"]), artists: artists(j["artists"]))
    }

    func collection(_ c: BeatCollection) async throws -> TrackList {
        switch c.kind {
        case .playlist:
            let j = try await call("/api/web/playlist/" + escape(c.id))
            let p = j["playlist"] as? [String: Any] ?? [:]
            return TrackList(title: str(p["name"]), subtitle: str(p["ownerName"]), coverUrl: str(p["coverUrl"]), tracks: tracks(j["tracks"]))
        case .album:
            let j = try await call("/api/web/album/" + escape(c.id))
            let a = j["album"] as? [String: Any] ?? [:]
            return TrackList(title: str(a["name"]), subtitle: str(a["artist"]), coverUrl: str(a["coverUrl"]), tracks: tracks(j["tracks"]))
        case .artist:
            let j = try await call("/api/web/artist/" + escape(c.id))
            let a = j["artist"] as? [String: Any] ?? [:]
            return TrackList(title: str(a["name"]), subtitle: "Top songs", coverUrl: str(a["coverUrl"]), tracks: tracks(j["topTracks"]))
        }
    }

    // MARK: JSON mapping

    private func str(_ v: Any?) -> String { v as? String ?? "" }

    private func objects(_ v: Any?) -> [[String: Any]] { v as? [[String: Any]] ?? [] }

    private func tracks(_ v: Any?) -> [Track] {
        objects(v).compactMap { o in
            let id = str(o["id"])
            guard !id.isEmpty,
                  let data = try? JSONSerialization.data(withJSONObject: o),
                  let json = String(data: data, encoding: .utf8) else { return nil }
            return Track(id: id, title: str(o["title"]), artist: str(o["artist"]), album: str(o["album"]),
                         duration: o["duration"] as? Int ?? 0, coverUrl: str(o["coverUrl"]), json: json)
        }
    }

    private func playlists(_ v: Any?) -> [BeatCollection] {
        objects(v).map { o in
            let count = o["trackCount"] as? Int ?? 0
            let comment = str(o["comment"])
            return BeatCollection(kind: .playlist, id: str(o["id"]), title: str(o["name"]),
                                  subtitle: comment.isEmpty ? "\(count) songs" : comment, coverUrl: str(o["coverUrl"]))
        }
    }

    private func mixes(_ v: Any?) -> [BeatCollection] {
        objects(v).map { o in
            BeatCollection(kind: .playlist, id: str(o["id"]), title: str(o["title"]), subtitle: str(o["subtitle"]),
                           coverUrl: (o["covers"] as? [String])?.first ?? "")
        }
    }

    private func albums(_ v: Any?) -> [BeatCollection] {
        objects(v).map { BeatCollection(kind: .album, id: str($0["id"]), title: str($0["name"]), subtitle: str($0["artist"]), coverUrl: str($0["coverUrl"])) }
    }

    private func artists(_ v: Any?) -> [BeatCollection] {
        objects(v).map { BeatCollection(kind: .artist, id: str($0["id"]), title: str($0["name"]), subtitle: "Artist", coverUrl: str($0["coverUrl"])) }
    }
}

