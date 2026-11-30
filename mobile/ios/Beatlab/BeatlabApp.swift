import SwiftUI
import WebKit

@main
struct BeatlabApp: App {
    var body: some Scene {
        WindowGroup {
            WebPlayerView()
                .ignoresSafeArea()
                .background(Color(red: 0x0B / 255, green: 0x0B / 255, blue: 0x0D / 255).ignoresSafeArea())
                .preferredColorScheme(.dark)
        }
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
