import SwiftUI
import WebKit

@main
struct BeatlabApp: App {
    var body: some Scene {
        WindowGroup {
            RootView()
        }
    }
}

/// The web player full screen. The status bar icons follow the page: dark
/// icons over a light page (light theme), light icons otherwise.
struct RootView: View {
    @ObservedObject private var bridge = WebBridge.shared

    var body: some View {
        WebPlayerView()
            .ignoresSafeArea()
            .background(Color(red: 0x0B / 255, green: 0x0B / 255, blue: 0x0D / 255).ignoresSafeArea())
            .preferredColorScheme(bridge.pageIsLight ? .light : .dark)
    }
}

/// Hosts the shared web view from `WebBridge` (the Beatlab web player).
struct WebPlayerView: UIViewRepresentable {
    func makeUIView(context: Context) -> UIView {
        let container = UIView()
        container.backgroundColor = UIColor(red: 0x0B / 255, green: 0x0B / 255, blue: 0x0D / 255, alpha: 1)
        let web = WebBridge.shared.webView
        web.removeFromSuperview()
        web.frame = container.bounds
        web.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        container.addSubview(web)
        return container
    }

    func updateUIView(_ uiView: UIView, context: Context) {}
}
