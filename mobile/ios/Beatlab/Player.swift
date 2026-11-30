import AVFoundation
import MediaPlayer
import UIKit

/// Single audio engine shared by the phone UI, lock screen, Control Center,
/// Bluetooth/steering-wheel buttons and CarPlay.
@MainActor
final class Player: ObservableObject {
    static let shared = Player()

    @Published private(set) var queue: [Track] = []
    @Published private(set) var index: Int = 0
    @Published private(set) var isPlaying = false
    @Published private(set) var position: Double = 0
    @Published private(set) var duration: Double = 0

    var current: Track? { queue.indices.contains(index) ? queue[index] : nil }
    var hasNext: Bool { index + 1 < queue.count }

    private let player = AVPlayer()
    private var timeObserver: Any?
    private var endObserver: NSObjectProtocol?
    private var statusObserver: NSKeyValueObservation?
    private var artworkCache: [String: UIImage] = [:]
    private var radioLoading = false
    private var trackStartedAt = Date()

    private init() {
        player.automaticallyWaitsToMinimizeStalling = true
        timeObserver = player.addPeriodicTimeObserver(forInterval: CMTime(seconds: 0.5, preferredTimescale: 600), queue: .main) { [weak self] t in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.position = t.seconds.isFinite ? t.seconds : 0
                if let d = self.player.currentItem?.duration.seconds, d.isFinite, d > 0 { self.duration = d }
                self.isPlaying = self.player.timeControlStatus != .paused
            }
        }
        setupRemoteCommands()
        NotificationCenter.default.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { [weak self] note in
            let raw = note.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0
            let typeRaw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt ?? 0
            MainActor.assumeIsolated {
                if typeRaw == AVAudioSession.InterruptionType.ended.rawValue,
                   AVAudioSession.InterruptionOptions(rawValue: raw).contains(.shouldResume) {
                    self?.player.play()
                }
            }
        }
    }

    // MARK: Queue control

    func play(_ tracks: [Track], startAt: Int = 0, shuffle: Bool = false) {
        guard !tracks.isEmpty else { return }
        var list = tracks
        var start = min(max(startAt, 0), tracks.count - 1)
        if shuffle {
            list.shuffle()
            start = 0
        }
        queue = list
        load(index: start, reason: .user)
    }

    func toggle() { isPlaying ? pause() : resume() }

    func pause() {
        player.pause()
        isPlaying = false
        updateNowPlaying()
    }

    func resume() {
        if player.currentItem == nil, current != nil { load(index: index, reason: .user); return }
        activateSession()
        player.play()
        isPlaying = true
        updateNowPlaying()
    }

    func next() {
        guard hasNext else { return }
        load(index: index + 1, reason: .skip)
    }

    func previous() {
        if position > 3 || index == 0 { seek(to: 0); return }
        load(index: index - 1, reason: .skip)
    }

    func seek(to seconds: Double) {
        player.seek(to: CMTime(seconds: seconds, preferredTimescale: 600))
        position = seconds
        updateNowPlaying()
    }

    func stop() {
        player.pause()
        player.replaceCurrentItem(with: nil)
        queue = []
        index = 0
        isPlaying = false
        MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
    }

    // MARK: Loading

    private enum Reason { case user, skip, finished }

    private func load(index newIndex: Int, reason: Reason) {
        if let prev = current {
            let listened = Date().timeIntervalSince(trackStartedAt)
            if reason == .finished { API.shared.event(prev.id, "complete") }
            else if reason == .skip && listened < 30 { API.shared.event(prev.id, "skip") }
        }
        index = newIndex
        guard let track = current, let url = API.shared.streamURL(for: track.id) else { return }
        let item = AVPlayerItem(url: url)
        if let endObserver { NotificationCenter.default.removeObserver(endObserver) }
        endObserver = NotificationCenter.default.addObserver(forName: .AVPlayerItemDidPlayToEndTime, object: item, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.handleEnd() }
        }
        statusObserver = item.observe(\.status) { [weak self] item, _ in
            if item.status == .failed {
                Task { @MainActor in self?.handleEnd() }
            }
        }
        position = 0
        duration = Double(track.duration)
        trackStartedAt = Date()
        player.replaceCurrentItem(with: item)
        activateSession()
        player.play()
        isPlaying = true
        API.shared.event(track.id, "play")
        updateNowPlaying()
        loadArtwork(for: track)
        extendWithRadioIfNeeded()
    }

    private func handleEnd() {
        if hasNext {
            load(index: index + 1, reason: .finished)
        } else {
            if let t = current { API.shared.event(t.id, "complete") }
            isPlaying = false
            updateNowPlaying()
        }
    }

    /// Keeps music going: when the queue is nearly done, append radio picks.
    private func extendWithRadioIfNeeded() {
        guard !radioLoading, let seed = current, queue.count - index <= 2 else { return }
        radioLoading = true
        Task {
            defer { radioLoading = false }
            let ids = queue.map(\.id)
            if let more = try? await API.shared.radio(seed: seed.id, exclude: ids) {
                let fresh = more.filter { !ids.contains($0.id) }
                queue.append(contentsOf: fresh)
                updateNowPlaying()
            }
        }
    }

    private func activateSession() {
        let s = AVAudioSession.sharedInstance()
        try? s.setCategory(.playback, mode: .default, policy: .longFormAudio)
        try? s.setActive(true)
    }

    // MARK: Now Playing & remote commands

    private func setupRemoteCommands() {
        let c = MPRemoteCommandCenter.shared()
        c.playCommand.addTarget { [weak self] _ in self?.resume(); return .success }
        c.pauseCommand.addTarget { [weak self] _ in self?.pause(); return .success }
        c.togglePlayPauseCommand.addTarget { [weak self] _ in self?.toggle(); return .success }
        c.nextTrackCommand.addTarget { [weak self] _ in self?.next(); return .success }
        c.previousTrackCommand.addTarget { [weak self] _ in self?.previous(); return .success }
        c.changePlaybackPositionCommand.addTarget { [weak self] e in
            guard let e = e as? MPChangePlaybackPositionCommandEvent else { return .commandFailed }
            self?.seek(to: e.positionTime)
            return .success
        }
        c.likeCommand.addTarget { [weak self] _ in self?.toggleStar(); return .success }
        c.likeCommand.localizedTitle = "Like"
    }

    func toggleStar() {
        guard var t = current else { return }
        t.isStarred.toggle()
        queue[index] = t
        let id = t.id, want = t.isStarred
        MPRemoteCommandCenter.shared().likeCommand.isActive = want
        Task { try? await API.shared.setStarred(id, want) }
    }

    private func updateNowPlaying() {
        guard let t = current else { return }
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: t.title,
            MPMediaItemPropertyArtist: t.artist,
            MPMediaItemPropertyAlbumTitle: t.album,
            MPMediaItemPropertyPlaybackDuration: duration,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: position,
            MPNowPlayingInfoPropertyPlaybackRate: isPlaying ? 1.0 : 0.0,
            MPNowPlayingInfoPropertyPlaybackQueueIndex: index,
            MPNowPlayingInfoPropertyPlaybackQueueCount: queue.count,
            MPNowPlayingInfoPropertyMediaType: MPNowPlayingInfoMediaType.audio.rawValue,
        ]
        if let img = artworkCache[t.id] {
            info[MPMediaItemPropertyArtwork] = MPMediaItemArtwork(boundsSize: img.size) { _ in img }
        }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = info
        MPNowPlayingInfoCenter.default().playbackState = isPlaying ? .playing : .paused
        MPRemoteCommandCenter.shared().nextTrackCommand.isEnabled = hasNext
        MPRemoteCommandCenter.shared().likeCommand.isActive = t.isStarred
    }

    private func loadArtwork(for t: Track) {
        guard artworkCache[t.id] == nil, let url = t.coverURL else { return }
        Task {
            guard let result = try? await URLSession.shared.data(from: url), let img = UIImage(data: result.0) else { return }
            artworkCache[t.id] = img
            if artworkCache.count > 60 { artworkCache.removeAll() ; artworkCache[t.id] = img }
            if current?.id == t.id { updateNowPlaying() }
        }
    }
}
