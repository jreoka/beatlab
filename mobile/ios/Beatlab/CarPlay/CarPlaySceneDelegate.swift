import CarPlay
import Combine
import UIKit

/// CarPlay audio app: Home / Mixes / Library tabs that drill into playlists,
/// albums and artists. Choosing something plays it in the web player
/// (`WebBridge`), and the system Now Playing screen mirrors it through
/// MPNowPlayingInfoCenter + remote commands.
final class CarPlaySceneDelegate: UIResponder, CPTemplateApplicationSceneDelegate {
    private var interfaceController: CPInterfaceController?
    private var tokenObserver: AnyCancellable?
    private let images = NSCache<NSString, UIImage>()

    func templateApplicationScene(_ templateApplicationScene: CPTemplateApplicationScene,
                                  didConnect interfaceController: CPInterfaceController) {
        self.interfaceController = interfaceController
        _ = WebBridge.shared // make sure the web player is running
        CPNowPlayingTemplate.shared.isUpNextButtonEnabled = false
        CPNowPlayingTemplate.shared.isAlbumArtistButtonEnabled = false
        // Rebuild when the user signs in or out on the phone.
        tokenObserver = API.shared.$token
            .map { !($0 ?? "").isEmpty }
            .removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.showRoot() }
    }

    func templateApplicationScene(_ templateApplicationScene: CPTemplateApplicationScene,
                                  didDisconnectInterfaceController interfaceController: CPInterfaceController) {
        tokenObserver = nil
        self.interfaceController = nil
    }

    // MARK: Root

    private func showRoot() {
        guard let ic = interfaceController else { return }
        guard API.shared.isSignedIn else {
            let item = CPListItem(text: "Sign in to Beatlab", detailText: "Open Beatlab on your iPhone to sign in")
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

        ic.setRootTemplate(CPTabBarTemplate(templates: [home, mixes, library]), animated: false, completion: nil)

        Task { @MainActor in
            await self.fillHome(home, mixes: mixes)
            await self.fillLibrary(library)
        }
    }

    private func loadingSection() -> CPListSection {
        CPListSection(items: [CPListItem(text: "Loading…", detailText: nil)])
    }

    private func errorSection(_ error: Error, retry: @escaping () -> Void) -> CPListSection {
        let item = CPListItem(text: "Couldn't load", detailText: "Tap to retry")
        item.handler = { _, done in retry(); done() }
        return CPListSection(items: [item])
    }

    @MainActor private func fillHome(_ home: CPListTemplate, mixes: CPListTemplate) async {
        do {
            let h = try await API.shared.home()
            var sections: [CPListSection] = []
            if !h.quickPicks.isEmpty { sections.append(trackSection("Quick picks", h.quickPicks, limit: 10)) }
            if !h.recent.isEmpty { sections.append(trackSection("Recently played", h.recent, limit: 8)) }
            if !h.albums.isEmpty { sections.append(collectionSection("Popular albums", h.albums)) }
            if !h.trending.isEmpty { sections.append(trackSection("Trending", h.trending, limit: 10)) }
            home.updateSections(capped(sections))

            let mixList = h.mixedForYou + h.madeForYou
            mixes.updateSections(mixList.isEmpty
                ? [CPListSection(items: [CPListItem(text: "No mixes yet", detailText: "Listen a little and they'll appear")])]
                : [collectionSection(nil, mixList)])
        } catch {
            let retry: () -> Void = { [weak self] in
                Task { @MainActor in await self?.fillHome(home, mixes: mixes) }
            }
            home.updateSections([errorSection(error, retry: retry)])
            mixes.updateSections([errorSection(error, retry: retry)])
        }
    }

    @MainActor private func fillLibrary(_ library: CPListTemplate) async {
        do {
            let l = try await API.shared.library()
            var top: [CPListItem] = []
            let liked = CPListItem(text: "Liked songs", detailText: "\(l.liked.count) songs", image: UIImage(systemName: "heart.fill"))
            liked.accessoryType = .disclosureIndicator
            liked.handler = { [weak self] _, done in
                self?.pushTrackList(title: "Liked songs", tracks: l.liked)
                done()
            }
            top.append(liked)
            var sections = [CPListSection(items: top)]
            if !l.playlists.isEmpty { sections.append(collectionSection("Playlists", l.playlists)) }
            if !l.albums.isEmpty { sections.append(collectionSection("Albums", l.albums)) }
            if !l.artists.isEmpty { sections.append(collectionSection("Artists", l.artists)) }
            library.updateSections(capped(sections))
        } catch {
            library.updateSections([errorSection(error) { [weak self] in
                Task { @MainActor in await self?.fillLibrary(library) }
            }])
        }
    }

    // MARK: Sections

    private func capped(_ sections: [CPListSection]) -> [CPListSection] {
        Array(sections.prefix(CPListTemplate.maximumSectionCount))
    }

    private func trackSection(_ title: String?, _ tracks: [Track], limit: Int = .max) -> CPListSection {
        let maxItems = min(limit, CPListTemplate.maximumItemCount)
        let items = tracks.prefix(maxItems).enumerated().map { i, t -> CPListItem in
            let item = CPListItem(text: t.title, detailText: t.artist)
            item.isPlaying = WebBridge.shared.state.title == t.title && WebBridge.shared.state.artist == t.artist
            item.handler = { [weak self] _, done in
                WebBridge.shared.play(tracks, startAt: i)
                self?.showNowPlaying()
                done()
            }
            loadImage(t.coverURL) { item.setImage($0) }
            return item
        }
        return CPListSection(items: items, header: title, sectionIndexTitle: nil)
    }

    private func collectionSection(_ title: String?, _ collections: [BeatCollection]) -> CPListSection {
        let items = collections.prefix(CPListTemplate.maximumItemCount).map { c -> CPListItem in
            let item = CPListItem(text: c.title, detailText: c.subtitle)
            item.accessoryType = .disclosureIndicator
            item.handler = { [weak self] _, done in
                Task { @MainActor in
                    if let list = try? await API.shared.collection(c) {
                        self?.pushTrackList(title: c.title, tracks: list.tracks)
                    }
                    done()
                }
            }
            loadImage(c.coverURL) { item.setImage($0) }
            return item
        }
        return CPListSection(items: items, header: title, sectionIndexTitle: nil)
    }

    private func pushTrackList(title: String, tracks: [Track]) {
        guard let ic = interfaceController else { return }
        var sections: [CPListSection] = []
        if !tracks.isEmpty {
            let play = CPListItem(text: "Play", detailText: nil, image: UIImage(systemName: "play.fill"))
            play.handler = { [weak self] _, done in WebBridge.shared.play(tracks); self?.showNowPlaying(); done() }
            let shuffle = CPListItem(text: "Shuffle", detailText: nil, image: UIImage(systemName: "shuffle"))
            shuffle.handler = { [weak self] _, done in WebBridge.shared.play(tracks, shuffle: true); self?.showNowPlaying(); done() }
            sections.append(CPListSection(items: [play, shuffle]))
            sections.append(trackSection(nil, tracks))
        } else {
            sections.append(CPListSection(items: [CPListItem(text: "No songs", detailText: nil)]))
        }
        ic.pushTemplate(CPListTemplate(title: title, sections: sections), animated: true, completion: nil)
    }

    private func showNowPlaying() {
        guard let ic = interfaceController, ic.topTemplate !== CPNowPlayingTemplate.shared else { return }
        ic.pushTemplate(CPNowPlayingTemplate.shared, animated: true, completion: nil)
    }

    // MARK: Artwork

    private func loadImage(_ url: URL?, apply: @escaping (UIImage) -> Void) {
        guard let url else { return }
        let key = url.absoluteString as NSString
        if let cached = images.object(forKey: key) { apply(cached); return }
        Task { @MainActor [weak self] in
            guard let result = try? await URLSession.shared.data(from: url),
                  let img = UIImage(data: result.0) else { return }
            self?.images.setObject(img, forKey: key)
            apply(img)
        }
    }
}
