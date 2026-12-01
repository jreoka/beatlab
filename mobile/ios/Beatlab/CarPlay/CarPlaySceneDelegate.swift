import CarPlay
import Combine
import UIKit

/// CarPlay audio app: Home / Mixes / Library tabs that drill into playlists,
/// albums and artists. Choosing something plays it in the web player
/// (`WebBridge`), and the system Now Playing screen mirrors it through
/// MPNowPlayingInfoCenter + remote commands, plus a heart button to like the
/// current song.
@MainActor
final class CarPlaySceneDelegate: UIResponder, CPTemplateApplicationSceneDelegate, CPTabBarTemplateDelegate {
    private var interfaceController: CPInterfaceController?
    private var observers: Set<AnyCancellable> = []
    private let images = NSCache<NSString, UIImage>()

    private var home: CPListTemplate?
    private var mixes: CPListTemplate?
    private var library: CPListTemplate?
    /// When each tab was last filled, so returning to a stale tab refreshes it.
    private var loadedAt: [ObjectIdentifier: Date] = [:]
    private static let staleAfter: TimeInterval = 10 * 60

    /// Song rows on screen, so the "now playing" marker follows the music.
    private var songRows: [(item: WeakItem, id: String)] = []
    /// Optimistic like state (track id, liked) until the web player confirms it.
    private var pendingLike: (id: String, liked: Bool)?

    func templateApplicationScene(_ templateApplicationScene: CPTemplateApplicationScene,
                                  didConnect interfaceController: CPInterfaceController) {
        self.interfaceController = interfaceController
        _ = WebBridge.shared // make sure the web player is running
        CPNowPlayingTemplate.shared.isUpNextButtonEnabled = false
        CPNowPlayingTemplate.shared.isAlbumArtistButtonEnabled = false

        // Rebuild when the user signs in or out on the phone.
        API.shared.$token
            .map { !($0 ?? "").isEmpty }
            .removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.showRoot() }
            .store(in: &observers)

        // Keep the playing marker and the heart button in step with playback.
        WebBridge.shared.$state
            .map { PlaybackKey(id: $0.trackId, title: $0.title, artist: $0.artist, liked: $0.liked, hasTrack: $0.hasTrack) }
            .removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] key in
                if let p = self?.pendingLike, p.id != key.id || p.liked == key.liked { self?.pendingLike = nil }
                self?.refreshPlayingMarkers()
                self?.refreshNowPlayingButtons()
            }
            .store(in: &observers)
    }

    func templateApplicationScene(_ templateApplicationScene: CPTemplateApplicationScene,
                                  didDisconnectInterfaceController interfaceController: CPInterfaceController) {
        observers.removeAll()
        songRows.removeAll()
        home = nil; mixes = nil; library = nil
        loadedAt.removeAll()
        self.interfaceController = nil
    }

    // MARK: Root

    private func showRoot() {
        guard let ic = interfaceController else { return }
        songRows.removeAll()
        guard API.shared.isSignedIn else {
            home = nil; mixes = nil; library = nil
            let item = CPListItem(text: "Sign in to Beatlab", detailText: "Open Beatlab on your iPhone to sign in",
                                  image: UIImage(systemName: "person.crop.circle"))
            let t = CPListTemplate(title: "Beatlab", sections: [CPListSection(items: [item])])
            ic.setRootTemplate(t, animated: false, completion: nil)
            return
        }
        let home = CPListTemplate(title: "Home", sections: [loadingSection()])
        home.tabImage = UIImage(systemName: "house.fill")
        let mixes = CPListTemplate(title: "Mixes", sections: [loadingSection()])
        mixes.tabImage = UIImage(systemName: "sparkles")
        let library = CPListTemplate(title: "Library", sections: [loadingSection()])
        library.tabImage = UIImage(systemName: "books.vertical.fill")
        self.home = home; self.mixes = mixes; self.library = library

        let tabs = CPTabBarTemplate(templates: [home, mixes, library])
        tabs.delegate = self
        ic.setRootTemplate(tabs, animated: false, completion: nil)

        Task {
            await self.fillHome()
            await self.fillLibrary()
        }
    }

    /// Coming back to a tab that hasn't been refreshed for a while reloads it.
    func tabBarTemplate(_ tabBarTemplate: CPTabBarTemplate, didSelect selectedTemplate: CPTemplate) {
        guard let loaded = loadedAt[ObjectIdentifier(selectedTemplate)],
              Date().timeIntervalSince(loaded) > Self.staleAfter else { return }
        Task {
            if selectedTemplate === library { await fillLibrary() } else { await fillHome() }
        }
    }

    private func loadingSection() -> CPListSection {
        CPListSection(items: [CPListItem(text: "Loading…", detailText: nil)])
    }

    private func messageSection(_ text: String, _ detail: String?, image: String) -> CPListSection {
        CPListSection(items: [CPListItem(text: text, detailText: detail, image: UIImage(systemName: image))])
    }

    private func errorSection(retry: @escaping () -> Void) -> CPListSection {
        let item = CPListItem(text: "Couldn't load", detailText: "Check your connection, then tap to retry",
                              image: UIImage(systemName: "arrow.clockwise"))
        item.handler = { _, done in retry(); done() }
        return CPListSection(items: [item])
    }

    private func fillHome() async {
        guard let home, let mixes else { return }
        do {
            let h = try await API.shared.home()
            let mixList = h.mixedForYou + h.madeForYou
            var sections: [CPListSection] = []
            if !mixList.isEmpty { sections.append(CPListSection(items: [imageRow("Your mixes", mixList)])) }
            if !h.quickPicks.isEmpty { sections.append(trackSection("Quick picks", h.quickPicks, limit: 10)) }
            if !h.recent.isEmpty { sections.append(trackSection("Recently played", h.recent, limit: 8)) }
            if !h.albums.isEmpty { sections.append(CPListSection(items: [imageRow("Popular albums", h.albums)])) }
            if !h.trending.isEmpty { sections.append(trackSection("Trending", h.trending, limit: 10)) }
            home.updateSections(capped(sections.isEmpty
                ? [messageSection("Nothing here yet", "Play something on your iPhone to get started", image: "music.note")]
                : sections))

            mixes.updateSections(mixList.isEmpty
                ? [messageSection("No mixes yet", "Listen a little and they'll appear", image: "sparkles")]
                : [collectionSection(nil, mixList)])
            loadedAt[ObjectIdentifier(home)] = Date()
            loadedAt[ObjectIdentifier(mixes)] = Date()
        } catch {
            let retry: () -> Void = { [weak self] in Task { await self?.fillHome() } }
            home.updateSections([errorSection(retry: retry)])
            mixes.updateSections([errorSection(retry: retry)])
        }
        refreshPlayingMarkers()
    }

    private func fillLibrary() async {
        guard let library else { return }
        do {
            let l = try await API.shared.library()
            let liked = CPListItem(text: "Liked songs", detailText: songCount(l.liked.count),
                                   image: UIImage(systemName: "heart.fill"))
            liked.accessoryType = .disclosureIndicator
            liked.handler = { [weak self] _, done in
                self?.pushTrackList(title: "Liked songs", tracks: l.liked)
                done()
            }
            var sections = [CPListSection(items: [liked])]
            if !l.playlists.isEmpty { sections.append(collectionSection("Playlists", l.playlists)) }
            if !l.albums.isEmpty { sections.append(collectionSection("Albums", l.albums)) }
            if !l.artists.isEmpty { sections.append(collectionSection("Artists", l.artists)) }
            library.updateSections(capped(sections))
            loadedAt[ObjectIdentifier(library)] = Date()
        } catch {
            library.updateSections([errorSection { [weak self] in Task { await self?.fillLibrary() } }])
        }
    }

    // MARK: Sections

    private func capped(_ sections: [CPListSection]) -> [CPListSection] {
        Array(sections.prefix(CPListTemplate.maximumSectionCount))
    }

    private func songCount(_ n: Int) -> String { n == 1 ? "1 song" : "\(n) songs" }

    private func trackSection(_ title: String?, _ tracks: [Track], limit: Int = .max) -> CPListSection {
        let maxItems = min(limit, CPListTemplate.maximumItemCount)
        let items = tracks.prefix(maxItems).enumerated().map { i, t -> CPListItem in
            let item = CPListItem(text: t.title, detailText: t.artist, image: placeholder(CPListItem.maximumImageSize))
            item.playingIndicatorLocation = .trailing
            item.isPlaying = isCurrent(t)
            item.handler = { [weak self] _, done in
                WebBridge.shared.play(tracks, startAt: i)
                self?.showNowPlaying()
                done()
            }
            songRows.append((WeakItem(item), t.id))
            loadImage(t.coverURL, size: CPListItem.maximumImageSize) { [weak item] in item?.setImage($0) }
            return item
        }
        return CPListSection(items: items, header: title, sectionIndexTitle: nil)
    }

    private func collectionSection(_ title: String?, _ collections: [BeatCollection]) -> CPListSection {
        let items = collections.prefix(CPListTemplate.maximumItemCount).map { c -> CPListItem in
            let item = CPListItem(text: c.title, detailText: c.subtitle, image: placeholder(CPListItem.maximumImageSize))
            item.accessoryType = .disclosureIndicator
            item.handler = { [weak self] _, done in
                Task { await self?.open(c); done() }
            }
            loadImage(c.coverURL, size: CPListItem.maximumImageSize) { [weak item] in item?.setImage($0) }
            return item
        }
        return CPListSection(items: items, header: title, sectionIndexTitle: nil)
    }

    /// A row of cover art (mixes, albums). Tapping a cover opens it; tapping
    /// the title shows the whole set as a list.
    private func imageRow(_ title: String, _ collections: [BeatCollection]) -> CPListImageRowItem {
        let shown = Array(collections.prefix(CPMaximumNumberOfGridImages))
        let size = CPListImageRowItem.maximumImageSize
        var covers = shown.map { _ in placeholder(size) }
        let row = CPListImageRowItem(text: title, images: covers)
        row.listImageRowHandler = { [weak self] _, index, done in
            guard index < shown.count else { done(); return }
            Task { await self?.open(shown[index]); done() }
        }
        row.handler = { [weak self] _, done in
            guard let self, let ic = self.interfaceController else { done(); return }
            ic.pushTemplate(CPListTemplate(title: title, sections: [self.collectionSection(nil, collections)]),
                            animated: true, completion: nil)
            done()
        }
        for (i, c) in shown.enumerated() {
            loadImage(c.coverURL, size: size) { [weak row] img in
                guard let row else { return }
                covers[i] = img
                row.update(covers)
            }
        }
        return row
    }

    /// Opens a playlist, mix, album or artist, or explains why it couldn't.
    private func open(_ c: BeatCollection) async {
        do {
            let list = try await API.shared.collection(c)
            pushTrackList(title: c.title, tracks: list.tracks)
        } catch {
            showAlert("Couldn't open \(c.title)")
        }
    }

    private func pushTrackList(title: String, tracks: [Track]) {
        guard let ic = interfaceController else { return }
        var sections: [CPListSection] = []
        if !tracks.isEmpty {
            let play = CPListItem(text: "Play", detailText: songCount(tracks.count), image: UIImage(systemName: "play.fill"))
            play.handler = { [weak self] _, done in WebBridge.shared.play(tracks); self?.showNowPlaying(); done() }
            let shuffle = CPListItem(text: "Shuffle", detailText: nil, image: UIImage(systemName: "shuffle"))
            shuffle.handler = { [weak self] _, done in WebBridge.shared.play(tracks, shuffle: true); self?.showNowPlaying(); done() }
            sections.append(CPListSection(items: [play, shuffle]))
            sections.append(trackSection(nil, tracks))
        } else {
            sections.append(messageSection("No songs", nil, image: "music.note"))
        }
        ic.pushTemplate(CPListTemplate(title: title, sections: sections), animated: true, completion: nil)
    }

    private func showNowPlaying() {
        guard let ic = interfaceController, ic.topTemplate !== CPNowPlayingTemplate.shared else { return }
        ic.pushTemplate(CPNowPlayingTemplate.shared, animated: true, completion: nil)
    }

    private func showAlert(_ title: String) {
        guard let ic = interfaceController else { return }
        let ok = CPAlertAction(title: "OK", style: .cancel) { [weak ic] _ in ic?.dismissTemplate(animated: true, completion: nil) }
        ic.presentTemplate(CPAlertTemplate(titleVariants: [title], actions: [ok]), animated: true, completion: nil)
    }

    // MARK: Now playing marker + like button

    private func isCurrent(_ t: Track) -> Bool {
        let s = WebBridge.shared.state
        guard s.hasTrack else { return false }
        return s.trackId.isEmpty ? (s.title == t.title && s.artist == t.artist) : s.trackId == t.id
    }

    private func refreshPlayingMarkers() {
        let s = WebBridge.shared.state
        songRows.removeAll { $0.item.value == nil }
        for row in songRows {
            guard let item = row.item.value else { continue }
            let playing = s.hasTrack && (s.trackId.isEmpty
                ? (item.text == s.title && item.detailText == s.artist)
                : row.id == s.trackId)
            if item.isPlaying != playing { item.isPlaying = playing }
        }
    }

    private func refreshNowPlayingButtons() {
        let s = WebBridge.shared.state
        guard s.hasTrack, !s.trackId.isEmpty else {
            CPNowPlayingTemplate.shared.updateNowPlayingButtons([])
            return
        }
        let liked = pendingLike?.id == s.trackId ? (pendingLike?.liked ?? s.liked) : s.liked
        let image = UIImage(systemName: liked ? "heart.fill" : "heart") ?? UIImage()
        let heart = CPNowPlayingImageButton(image: image) { [weak self] _ in
            guard let self else { return }
            let s = WebBridge.shared.state
            guard !s.trackId.isEmpty else { return }
            let current = self.pendingLike?.id == s.trackId ? (self.pendingLike?.liked ?? s.liked) : s.liked
            self.pendingLike = (s.trackId, !current)
            WebBridge.shared.toggleLike()
            self.refreshNowPlayingButtons()
        }
        CPNowPlayingTemplate.shared.updateNowPlayingButtons([heart])
    }

    // MARK: Artwork

    /// A dark rounded tile shown until the cover art arrives.
    private func placeholder(_ size: CGSize) -> UIImage {
        let key = "placeholder-\(Int(size.width))x\(Int(size.height))" as NSString
        if let cached = images.object(forKey: key) { return cached }
        let img = UIGraphicsImageRenderer(size: size).image { ctx in
            UIColor(white: 0.18, alpha: 1).setFill()
            UIBezierPath(roundedRect: CGRect(origin: .zero, size: size), cornerRadius: size.width * 0.12).fill()
        }
        images.setObject(img, forKey: key)
        return img
    }

    /// Loads cover art, scaled down to what CarPlay shows (keeps memory low).
    private func loadImage(_ url: URL?, size: CGSize, apply: @escaping (UIImage) -> Void) {
        guard let url else { return }
        let key = "\(url.absoluteString)@\(Int(size.width))" as NSString
        if let cached = images.object(forKey: key) { apply(cached); return }
        Task { [weak self] in
            guard let result = try? await URLSession.shared.data(from: url),
                  let full = UIImage(data: result.0) else { return }
            let scale = UIScreen.main.scale
            let target = CGSize(width: size.width, height: size.height)
            let fmt = UIGraphicsImageRendererFormat()
            fmt.scale = scale
            let img = UIGraphicsImageRenderer(size: target, format: fmt).image { _ in
                full.draw(in: CGRect(origin: .zero, size: target))
            }
            self?.images.setObject(img, forKey: key)
            apply(img)
        }
    }
}

/// What the CarPlay UI cares about in the player state (ignores position ticks).
private struct PlaybackKey: Equatable {
    let id: String
    let title: String
    let artist: String
    let liked: Bool
    let hasTrack: Bool
}

private final class WeakItem {
    weak var value: CPListItem?
    init(_ value: CPListItem) { self.value = value }
}
