import SwiftUI

let accent = Color(red: 0x1E / 255, green: 0xD7 / 255, blue: 0x60 / 255)
let muted = Color(white: 0.66)
let appBackground = Color(red: 0x0B / 255, green: 0x0B / 255, blue: 0x0D / 255)

@main
struct BeatlabApp: App {
    @StateObject private var api = API.shared
    @StateObject private var player = Player.shared

    var body: some Scene {
        WindowGroup {
            Group {
                if api.isSignedIn {
                    RootView()
                } else {
                    SignInView()
                }
            }
            .environmentObject(api)
            .environmentObject(player)
            .tint(accent)
            .preferredColorScheme(.dark)
        }
    }
}
