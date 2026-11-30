import Foundation

struct Track: Identifiable, Hashable, Decodable {
    let id: String
    let title: String
    let artist: String
    let album: String
    let albumId: String
    let artistId: String
    let duration: Int
    let coverUrl: String
    var isStarred: Bool

    enum CodingKeys: String, CodingKey {
        case id, title, artist, album, albumId, artistId, duration, coverUrl, isStarred
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        title = (try? c.decode(String.self, forKey: .title)) ?? ""
        artist = (try? c.decode(String.self, forKey: .artist)) ?? ""
        album = (try? c.decode(String.self, forKey: .album)) ?? ""
        albumId = (try? c.decode(String.self, forKey: .albumId)) ?? ""
        artistId = (try? c.decode(String.self, forKey: .artistId)) ?? ""
        duration = (try? c.decode(Int.self, forKey: .duration)) ?? 0
        coverUrl = (try? c.decode(String.self, forKey: .coverUrl)) ?? ""
        isStarred = (try? c.decode(Bool.self, forKey: .isStarred)) ?? false
    }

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

enum SignInOutcome {
    case success
    case needsWeb(String)
    case failure(String)
}

struct APIError: LocalizedError {
    let status: Int
    let message: String
    var errorDescription: String? { message }
}

/// Client for the Beatlab web API. Auth is the bearer session token the web
/// player also uses.
@MainActor
final class API: ObservableObject {
    static let shared = API()

    nonisolated static let server: String = {
        let fromPlist = Bundle.main.object(forInfoDictionaryKey: "BeatlabServerURL") as? String ?? ""
        return fromPlist.isEmpty ? "https://beatlab.dill.moe" : fromPlist
    }()

    @Published private(set) var token: String? = UserDefaults.standard.string(forKey: "beatlab_token")

    var isSignedIn: Bool { !(token ?? "").isEmpty }

    let clientId: String = {
        if let id = UserDefaults.standard.string(forKey: "beatlab_client_id") { return id }
        let id = UUID().uuidString
        UserDefaults.standard.set(id, forKey: "beatlab_client_id")
        return id
    }()

    func setToken(_ value: String?) {
        token = value
        UserDefaults.standard.set(value, forKey: "beatlab_token")
    }

    nonisolated static func absolute(_ path: String) -> URL? {
        if path.isEmpty { return nil }
        return URL(string: path.hasPrefix("http") ? path : server + path)
    }

    func streamURL(for trackId: String) -> URL? {
        var c = URLComponents(string: API.server + "/api/web/stream/" + escape(trackId))
        c?.queryItems = [URLQueryItem(name: "token", value: token ?? "")]
        return c?.url
    }

    private func escape(_ s: String) -> String {
        s.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(CharacterSet(charactersIn: "-._~"))) ?? s
    }

    // MARK: HTTP

    private func call(_ method: String, _ path: String, body: [String: Any]? = nil) async throws -> [String: Any] {
        guard let url = URL(string: API.server + path) else { throw APIError(status: 0, message: "Bad URL") }
        var req = URLRequest(url: url)
        req.httpMethod = method
        req.timeoutInterval = 30
        if let token, !token.isEmpty { req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        if method != "GET" {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body ?? [:])
        }
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] ?? [:]
        if status == 401 && !path.hasPrefix("/api/web/auth/") {
            setToken(nil)
        }
        if !(200..<300).contains(status) {
            if json["captchaRequired"] != nil || json["mfaRequired"] != nil { return json }
            throw APIError(status: status, message: (json["error"] as? String) ?? "Request failed (\(status))")
        }
        return json
    }

    // MARK: Auth

    func signIn(username: String, password: String) async -> SignInOutcome {
        do {
            let res = try await call("POST", "/api/web/auth/signin", body: ["username": username, "password": password])
            if let tok = res["token"] as? String, !tok.isEmpty {
                setToken(tok)
                return .success
            }
            if res["mfaRequired"] as? Bool == true { return .needsWeb("Two-factor authentication is required.") }
            if res["restoreRequired"] as? Bool == true { return .needsWeb("This account needs to be restored.") }
            if res["captchaRequired"] as? Bool == true { return .needsWeb("A security check is required.") }
            return .failure((res["error"] as? String) ?? "Sign-in failed")
        } catch {
            return .failure(error.localizedDescription)
        }
    }

    func signOut() async {
        _ = try? await call("POST", "/api/web/auth/signout")
        setToken(nil)
    }

    // MARK: Browse

    func home() async throws -> HomeData {
        let j = try await call("GET", "/api/web/home")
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
        let j = try await call("GET", "/api/web/library")
        return LibraryData(
            playlists: playlists(j["playlists"]),
            liked: tracks(j["likedTracks"]),
            recent: tracks(j["recentTracks"]),
            albums: albums(j["savedAlbums"]),
            artists: artists(j["followedArtists"])
        )
    }

    func search(_ q: String) async throws -> SearchData {
        let j = try await call("GET", "/api/web/search?q=" + escape(q))
        return SearchData(tracks: tracks(j["tracks"]), albums: albums(j["albums"]), artists: artists(j["artists"]))
    }

    func collection(_ c: BeatCollection) async throws -> TrackList {
        switch c.kind {
        case .playlist:
            let j = try await call("GET", "/api/web/playlist/" + escape(c.id))
            let p = j["playlist"] as? [String: Any] ?? [:]
            return TrackList(title: str(p["name"]), subtitle: str(p["ownerName"]), coverUrl: str(p["coverUrl"]), tracks: tracks(j["tracks"]))
        case .album:
            let j = try await call("GET", "/api/web/album/" + escape(c.id))
            let a = j["album"] as? [String: Any] ?? [:]
            return TrackList(title: str(a["name"]), subtitle: str(a["artist"]), coverUrl: str(a["coverUrl"]), tracks: tracks(j["tracks"]))
        case .artist:
            let j = try await call("GET", "/api/web/artist/" + escape(c.id))
            let a = j["artist"] as? [String: Any] ?? [:]
            return TrackList(title: str(a["name"]), subtitle: "Top songs", coverUrl: str(a["coverUrl"]), tracks: tracks(j["topTracks"]))
        }
    }

    func radio(seed: String, exclude: [String]) async throws -> [Track] {
        let ex = exclude.suffix(50).joined(separator: ",")
        let j = try await call("GET", "/api/web/radio?seed=\(escape(seed))&exclude=\(escape(ex))")
        return tracks(j["tracks"])
    }

    func setStarred(_ trackId: String, _ starred: Bool) async throws {
        _ = try await call("POST", "/api/web/star", body: ["id": trackId, "starred": starred, "kind": "track"])
    }

    /// Feeds the server's taste engine (plays, skips, completions).
    func event(_ trackId: String, _ kind: String) {
        Task { _ = try? await call("POST", "/api/web/event", body: ["trackId": trackId, "kind": kind, "value": 1, "clientId": clientId]) }
    }

    // MARK: JSON mapping

    private func str(_ v: Any?) -> String { v as? String ?? "" }

    private func objects(_ v: Any?) -> [[String: Any]] { v as? [[String: Any]] ?? [] }

    private func tracks(_ v: Any?) -> [Track] {
        guard let arr = v as? [Any], let data = try? JSONSerialization.data(withJSONObject: arr) else { return [] }
        // Decode one by one so a single odd entry never hides a whole shelf.
        guard let raw = try? JSONDecoder().decode([FailableTrack].self, from: data) else { return [] }
        return raw.compactMap(\.track)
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

private struct FailableTrack: Decodable {
    let track: Track?
    init(from decoder: Decoder) throws { track = try? Track(from: decoder) }
}
