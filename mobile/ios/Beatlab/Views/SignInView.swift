import SwiftUI
import WebKit

struct SignInView: View {
    @EnvironmentObject var api: API
    @State private var username = ""
    @State private var password = ""
    @State private var busy = false
    @State private var error: String?
    @State private var needsWeb: String?
    @State private var showWeb = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Spacer()
            Text("Beatlab").font(.system(size: 44, weight: .black)).foregroundColor(accent)
            Text("Sign in to start listening").foregroundColor(muted)
            TextField("Username", text: $username)
                .textContentType(.username)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .padding().background(Color.white.opacity(0.08)).cornerRadius(10)
                .padding(.top, 16)
            SecureField("Password", text: $password)
                .textContentType(.password)
                .padding().background(Color.white.opacity(0.08)).cornerRadius(10)
                .onSubmit(submit)
            if let error { Text(error).foregroundColor(.red).font(.footnote) }
            if let needsWeb { Text("\(needsWeb) Continue on the Beatlab sign-in page.").foregroundColor(muted).font(.footnote) }
            Button(action: { needsWeb != nil ? (showWeb = true) : submit() }) {
                Group {
                    if busy { ProgressView().tint(.black) }
                    else { Text(needsWeb != nil ? "Continue" : "Sign in").bold() }
                }
                .frame(maxWidth: .infinity).padding().background(accent).foregroundColor(.black).cornerRadius(25)
            }
            .disabled(busy)
            Button("Create an account or sign in on the web") { showWeb = true }
                .foregroundColor(muted).frame(maxWidth: .infinity).font(.footnote)
            Spacer()
        }
        .padding(28)
        .background(appBackground.ignoresSafeArea())
        .sheet(isPresented: $showWeb) { WebSignInView() }
    }

    private func submit() {
        guard !busy, !username.isEmpty, !password.isEmpty else { return }
        busy = true
        error = nil
        Task {
            switch await api.signIn(username: username.trimmingCharacters(in: .whitespaces), password: password) {
            case .success: break
            case .needsWeb(let reason): needsWeb = reason
            case .failure(let message): error = message
            }
            busy = false
        }
    }
}

/// Fallback sign-in through the web player (security check, 2FA, restore).
/// Copies the session token out of the page's localStorage once it appears.
struct WebSignInView: UIViewRepresentable {
    @Environment(\.dismiss) private var dismiss

    func makeCoordinator() -> Coordinator { Coordinator(dismiss: { dismiss() }) }

    func makeUIView(context: Context) -> WKWebView {
        let web = WKWebView(frame: .zero, configuration: WKWebViewConfiguration())
        web.load(URLRequest(url: URL(string: API.server + "/")!))
        context.coordinator.start(web)
        return web
    }

    func updateUIView(_ uiView: WKWebView, context: Context) {}

    static func dismantleUIView(_ uiView: WKWebView, coordinator: Coordinator) { coordinator.timer?.invalidate() }

    @MainActor final class Coordinator {
        var timer: Timer?
        let dismiss: () -> Void
        init(dismiss: @escaping () -> Void) { self.dismiss = dismiss }

        func start(_ web: WKWebView) {
            timer = Timer.scheduledTimer(withTimeInterval: 0.8, repeats: true) { [weak self, weak web] _ in
                MainActor.assumeIsolated {
                    web?.evaluateJavaScript("localStorage.getItem('beatlab_token') || ''") { value, _ in
                        guard let tok = value as? String, !tok.isEmpty, tok != "null" else { return }
                        self?.timer?.invalidate()
                        API.shared.setToken(tok)
                        self?.dismiss()
                    }
                }
            }
        }
    }
}
