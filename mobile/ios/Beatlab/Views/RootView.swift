import SwiftUI

struct RootView: View {
    @EnvironmentObject var player: Player
    @State private var showNowPlaying = false

    var body: some View {
        TabView {
            NavigationStack { HomeView() }
                .safeAreaInset(edge: .bottom) { mini }
                .tabItem { Label("Home", systemImage: "house.fill") }
            NavigationStack { SearchView() }
                .safeAreaInset(edge: .bottom) { mini }
                .tabItem { Label("Search", systemImage: "magnifyingglass") }
            NavigationStack { LibraryView() }
                .safeAreaInset(edge: .bottom) { mini }
                .tabItem { Label("Library", systemImage: "books.vertical.fill") }
        }
        .sheet(isPresented: $showNowPlaying) { NowPlayingView() }
    }

    @ViewBuilder private var mini: some View {
        if player.current != nil {
            MiniPlayer().onTapGesture { showNowPlaying = true }
        }
    }
}
