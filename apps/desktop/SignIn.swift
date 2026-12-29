import AppKit
import Darwin
import Foundation
import WebKit

private let ehURL = "https://e-hentai.org/"
private let exURL = "https://exhentai.org/"
private let forumsURL = "https://forums.e-hentai.org/"
private let nhURL = "https://nhentai.net/"
private let exOpensScript = "!!document.querySelector('input[name=f_search], .glink')"
private let exOpens = "ExHentai opens for this account."
private let proxyRefused =
    "This window can't sign in through a proxy that asks for a password. Use another network and try again."
private let exClosed = "ExHentai does not open for this account."
private let allowedRoutesPattern =
    #"^https://(?:e-hentai\.org/(?:uconfig|home)\.php|exhentai\.org/uconfig\.php|nhentai\.net/g/[1-9][0-9]{0,19}/|(?:(?:alt|www)\.)?hentaiverse\.org/(?:\?s=Battle&(?:ss=ba&)?encounter=[a-zA-Z0-9_-]{1,256})?)$"#

private func rgbColor(_ hex: UInt32) -> NSColor {
    let r = CGFloat((hex >> 16) & 0xff) / 255.0
    let g = CGFloat((hex >> 8) & 0xff) / 255.0
    let b = CGFloat(hex & 0xff) / 255.0
    return NSColor(srgbRed: r, green: g, blue: b, alpha: 1.0)
}

private func readDestination() -> URL? {
    var bytes = [UInt8]()
    bytes.reserveCapacity(512)
    var ch: UInt8 = 0
    for _ in 0..<512 {
        let n = Darwin.read(STDIN_FILENO, &ch, 1)
        if n <= 0 {
            return nil
        }
        if ch == 10 {
            guard let address = String(bytes: bytes, encoding: .ascii),
                  let regex = try? NSRegularExpression(pattern: allowedRoutesPattern),
                  regex.firstMatch(
                      in: address,
                      range: NSRange(address.startIndex..<address.endIndex, in: address)
                  ) != nil,
                  let url = URL(string: address)
            else {
                return nil
            }
            return url
        }
        if ch < 33 || ch > 126 {
            return nil
        }
        bytes.append(ch)
    }
    return nil
}

/// A store that leaves nothing on disk. Where the system knows the setting, macOS
/// also stops looking up proxy passwords in the Keychain by itself.
@MainActor
private func privateStore() -> WKWebsiteDataStore {
    let allocate = NSSelectorFromString("alloc")
    let prepare = Selector(("initNonPersistentConfiguration"))
    let create = Selector(("_initWithConfiguration:"))
    guard let kind = NSClassFromString("_WKWebsiteDataStoreConfiguration") as? NSObject.Type,
          kind.instancesRespond(to: prepare),
          kind.instancesRespond(to: Selector(("setPreventsSystemHTTPProxyAuthentication:"))),
          WKWebsiteDataStore.instancesRespond(to: create),
          let settings = kind.perform(allocate)?.takeUnretainedValue()
              .perform(prepare)?.takeRetainedValue() as? NSObject
    else {
        return .nonPersistent()
    }
    settings.setValue(true, forKey: "preventsSystemHTTPProxyAuthentication")
    let store = (WKWebsiteDataStore.self as NSObject.Type).perform(allocate)?
        .takeUnretainedValue().perform(create, with: settings)?.takeRetainedValue()
    return store as? WKWebsiteDataStore ?? .nonPersistent()
}

private func isDnsHost(_ host: String) -> Bool {
    if host.isEmpty || host.contains(":") {
        return false
    }
    var addr4 = in_addr()
    if inet_pton(AF_INET, host, &addr4) == 1 {
        return false
    }
    return true
}

private func startParentWatchdog() {
    Thread.detachNewThread {
        var byte: UInt8 = 0
        _ = Darwin.read(STDIN_FILENO, &byte, 1)
        Darwin._exit(1)
    }
}

private func writeAllStdout(_ data: Data) {
    data.withUnsafeBytes { raw in
        guard let base = raw.baseAddress else { return }
        var written = 0
        while written < raw.count {
            let n = Darwin.write(STDOUT_FILENO, base.advanced(by: written), raw.count - written)
            if n <= 0 { break }
            written += n
        }
    }
}

@MainActor
private final class SignInWindow: NSWindow {
    var onEscape: (() -> Void)?
    var onBackShortcut: (() -> Void)?

    override func cancelOperation(_ sender: Any?) {
        onEscape?()
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        if event.keyCode == 53 {
            onEscape?()
            return true
        }
        if (flags == .option && event.keyCode == 123)
            || (flags == .command && event.charactersIgnoringModifiers == "[")
        {
            onBackShortcut?()
            return true
        }
        return super.performKeyEquivalent(with: event)
    }
}

@MainActor
private final class SignInController: NSObject, NSApplicationDelegate, NSWindowDelegate,
    WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler
{
    private let nh: Bool
    private let dark: Bool
    private let destination: URL?
    private let lifetime: String
    private var window: SignInWindow!
    private var webView: WKWebView!
    private var statusLabel: NSTextField!
    private var backButton: NSButton!
    private var reloadButton: NSButton!
    private var finishButton: NSButton!
    private var cancelButton: NSButton!
    private var forumSession: [String: Any]?
    private var visitingEx = false
    private var refusedProxy = false
    private var closing = false
    private var exitCode: Int32 = 1
    private var outputData: Data?
    private let webCryptoKey = Data((0..<16).map { _ in UInt8.random(in: .min ... .max) })

    init(nh: Bool, remember: Bool, dark: Bool, destination: URL?) {
        self.nh = nh
        self.dark = dark
        self.destination = destination
        if destination != nil {
            self.lifetime = "Private view"
        } else {
            self.lifetime = remember ? "Remember on this Mac" : "This session only"
        }
        super.init()
    }

    private func allowed(_ address: String) -> Bool {
        if address.contains("\\") {
            return false
        }
        guard let components = URLComponents(string: address),
              components.scheme?.lowercased() == "https",
              components.port == nil,
              components.user == nil,
              components.password == nil,
              let host = components.host?.lowercased(),
              !host.isEmpty
        else {
            return false
        }
        if let destination, let targetHost = destination.host?.lowercased() {
            if !isDnsHost(host) {
                return false
            }
            if host == targetHost {
                return true
            }
            if targetHost == "nhentai.net" {
                return false
            }
            if host == "forums.e-hentai.org" {
                return true
            }
            return targetHost.hasSuffix("hentaiverse.org")
                && (host == "hentaiverse.org"
                    || host == "www.hentaiverse.org"
                    || host == "alt.hentaiverse.org")
        }
        if nh {
            return host == "nhentai.net"
        }
        return host == "forums.e-hentai.org"
            || host == "e-hentai.org"
            || host == "exhentai.org"
    }

    private func loadLogo() -> NSImage? {
        let filename = dark ? "lockup-dark.png" : "lockup-light.png"
        let exe = URL(fileURLWithPath: CommandLine.arguments[0]).resolvingSymlinksInPath()
        let candidates = [
            exe.deletingLastPathComponent().deletingLastPathComponent()
                .appendingPathComponent("Resources").appendingPathComponent(filename),
            exe.deletingLastPathComponent().appendingPathComponent(filename),
        ]
        for candidate in candidates {
            if let img = NSImage(contentsOf: candidate) {
                return img
            }
        }
        return nil
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let bg = rgbColor(dark ? 0x0d0e13 : 0xf3f3f9)
        let ink = rgbColor(dark ? 0xf2f2fa : 0x191927)
        let rule = rgbColor(dark ? 0x8e91a6 : 0x5f6177)
        let primary = rgbColor(dark ? 0x73e3bd : 0x06614a)
        let onPrimary = rgbColor(dark ? 0x0d0e13 : 0xffffff)

        let screen = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1280, height: 800)
        let width = min(930.0, screen.width)
        let height = min(780.0, screen.height)
        let frame = NSRect(
            x: screen.midX - width / 2.0,
            y: screen.midY - height / 2.0,
            width: width,
            height: height
        )

        window = SignInWindow(
            contentRect: frame,
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        window.backgroundColor = bg
        window.minSize = NSSize(width: min(640.0, screen.width), height: min(360.0, screen.height))
        if let destination, let host = destination.host {
            window.title = "Koma  |  \(host)"
        } else {
            window.title = "Koma  |  " + (nh ? "nhentai sign-in" : "ExHentai sign-in")
        }
        window.delegate = self
        window.onEscape = { [weak self] in self?.closeWindow() }
        window.onBackShortcut = { [weak self] in
            guard let self, self.destination != nil, self.webView.canGoBack else { return }
            self.webView.goBack()
        }

        let root = NSView(frame: NSRect(x: 0, y: 0, width: width, height: height))
        root.wantsLayer = true
        root.layer?.backgroundColor = bg.cgColor
        window.contentView = root

        let header = NSView()
        header.translatesAutoresizingMaskIntoConstraints = false
        header.wantsLayer = true
        header.layer?.backgroundColor = bg.cgColor

        let logoView = NSImageView()
        logoView.translatesAutoresizingMaskIntoConstraints = false
        logoView.imageScaling = .scaleProportionallyDown
        if let logo = loadLogo() {
            logoView.image = logo
        }

        statusLabel = NSTextField(labelWithString: "\(lifetime)  ·  Opening a private window…")
        statusLabel.translatesAutoresizingMaskIntoConstraints = false
        statusLabel.textColor = ink
        statusLabel.font = NSFont.systemFont(ofSize: 13)
        statusLabel.lineBreakMode = .byTruncatingTail

        header.addSubview(logoView)
        header.addSubview(statusLabel)

        let config = WKWebViewConfiguration()
        config.websiteDataStore = privateStore()
        let setDelegate = Selector(("set_delegate:"))
        if config.websiteDataStore.responds(to: setDelegate) {
            config.websiteDataStore.perform(setDelegate, with: self)
        }
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        if nh && destination == nil {
            let scriptSource = """
            (function() {
              const target = "/api/v2/auth/login";
              function matches(url) {
                try {
                  const u = new URL(String(url), window.location.href);
                  return u.origin === "https://nhentai.net" && u.pathname === target;
                } catch (_) { return false; }
              }
              function report(text) {
                if (typeof text !== "string" || text.length === 0 || text.length > 65536) return;
                try {
                  const data = JSON.parse(text);
                  if (data && typeof data.access_token === "string" && data.access_token.length > 0 &&
                      typeof data.refresh_token === "string" && data.refresh_token.length > 0) {
                    window.webkit.messageHandlers.komaAuth.postMessage({
                      access_token: data.access_token,
                      refresh_token: data.refresh_token
                    });
                  }
                } catch (_) {}
              }
              const origFetch = window.fetch;
              if (typeof origFetch === "function") {
                window.fetch = function(input, init) {
                  const url = (typeof input === "string") ? input : (input && input.url ? input.url : "");
                  const method = ((init && init.method) || (input && input.method) || "GET").toUpperCase();
                  const p = origFetch.apply(this, arguments);
                  if (method === "POST" && matches(url)) {
                    p.then(function(res) {
                      if (res && res.status === 200) {
                        res.clone().text().then(report).catch(function() {});
                      }
                    }).catch(function() {});
                  }
                  return p;
                };
              }
              const origOpen = XMLHttpRequest.prototype.open;
              const origSend = XMLHttpRequest.prototype.send;
              XMLHttpRequest.prototype.open = function(method, url) {
                this.__komaMethod = String(method || "GET").toUpperCase();
                this.__komaUrl = url;
                return origOpen.apply(this, arguments);
              };
              XMLHttpRequest.prototype.send = function() {
                if (this.__komaMethod === "POST" && matches(this.__komaUrl)) {
                  this.addEventListener("load", function() {
                    if (this.status === 200) report(this.responseText);
                  });
                }
                return origSend.apply(this, arguments);
              };
            })();
            """
            let userScript = WKUserScript(
                source: scriptSource,
                injectionTime: .atDocumentStart,
                forMainFrameOnly: true
            )
            config.userContentController.addUserScript(userScript)
            config.userContentController.add(self, name: "komaAuth")
        }

        webView = WKWebView(frame: .zero, configuration: config)
        webView.translatesAutoresizingMaskIntoConstraints = false
        webView.navigationDelegate = self
        webView.uiDelegate = self
        if #available(macOS 13.3, *) {
            webView.isInspectable = false
        }

        let footer = NSView()
        footer.translatesAutoresizingMaskIntoConstraints = false
        footer.wantsLayer = true
        footer.layer?.backgroundColor = bg.cgColor

        let buttonStack = NSStackView()
        buttonStack.translatesAutoresizingMaskIntoConstraints = false
        buttonStack.orientation = .horizontal
        buttonStack.spacing = 8

        func styleButton(_ button: NSButton, accent: Bool) {
            button.bezelStyle = .rounded
            button.wantsLayer = true
            button.layer?.cornerRadius = 4
            button.layer?.borderWidth = 1
            button.layer?.borderColor = (accent ? primary : rule).cgColor
            button.layer?.backgroundColor = (accent ? primary : bg).cgColor
            button.isBordered = false
            let title = NSMutableAttributedString(
                string: button.title,
                attributes: [
                    .foregroundColor: accent ? onPrimary : ink,
                    .font: NSFont.systemFont(ofSize: 13, weight: accent ? .semibold : .regular),
                ]
            )
            button.attributedTitle = title
            button.contentTintColor = accent ? onPrimary : ink
        }

        cancelButton = NSButton(
            title: destination != nil ? "Return to Koma" : "Cancel",
            target: self,
            action: #selector(handleCancel)
        )
        styleButton(cancelButton, accent: false)
        cancelButton.widthAnchor.constraint(greaterThanOrEqualToConstant: 88).isActive = true
        cancelButton.heightAnchor.constraint(equalToConstant: 32).isActive = true

        backButton = NSButton(title: "Back", target: self, action: #selector(handleBack))
        styleButton(backButton, accent: false)
        backButton.isEnabled = false
        backButton.widthAnchor.constraint(greaterThanOrEqualToConstant: 68).isActive = true
        backButton.heightAnchor.constraint(equalToConstant: 32).isActive = true

        reloadButton = NSButton(title: "Reload", target: self, action: #selector(handleReload))
        styleButton(reloadButton, accent: false)
        reloadButton.isEnabled = false
        reloadButton.widthAnchor.constraint(greaterThanOrEqualToConstant: 76).isActive = true
        reloadButton.heightAnchor.constraint(equalToConstant: 32).isActive = true

        finishButton = NSButton(
            title: "Continue after forum sign-in",
            target: self,
            action: #selector(handleContinueForum)
        )
        styleButton(finishButton, accent: true)
        finishButton.isEnabled = false
        finishButton.widthAnchor.constraint(greaterThanOrEqualToConstant: 210).isActive = true
        finishButton.heightAnchor.constraint(equalToConstant: 32).isActive = true

        if destination != nil {
            buttonStack.addArrangedSubview(backButton)
            buttonStack.addArrangedSubview(reloadButton)
            buttonStack.addArrangedSubview(cancelButton)
        } else if !nh {
            buttonStack.addArrangedSubview(finishButton)
            buttonStack.addArrangedSubview(cancelButton)
        } else {
            buttonStack.addArrangedSubview(cancelButton)
        }

        footer.addSubview(buttonStack)

        root.addSubview(header)
        root.addSubview(webView)
        root.addSubview(footer)

        let hasLogo = logoView.image != nil
        NSLayoutConstraint.activate([
            header.topAnchor.constraint(equalTo: root.topAnchor),
            header.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            header.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            header.heightAnchor.constraint(equalToConstant: 52),

            logoView.leadingAnchor.constraint(equalTo: header.leadingAnchor, constant: 12),
            logoView.centerYAnchor.constraint(equalTo: header.centerYAnchor),
            logoView.widthAnchor.constraint(equalToConstant: hasLogo ? 104 : 0),
            logoView.heightAnchor.constraint(equalToConstant: 28),

            statusLabel.leadingAnchor.constraint(
                equalTo: logoView.trailingAnchor,
                constant: hasLogo ? 12 : 0
            ),
            statusLabel.trailingAnchor.constraint(equalTo: header.trailingAnchor, constant: -12),
            statusLabel.centerYAnchor.constraint(equalTo: header.centerYAnchor),

            webView.topAnchor.constraint(equalTo: header.bottomAnchor),
            webView.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            webView.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            webView.bottomAnchor.constraint(equalTo: footer.topAnchor),

            footer.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            footer.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            footer.bottomAnchor.constraint(equalTo: root.bottomAnchor),
            footer.heightAnchor.constraint(equalToConstant: 48),

            buttonStack.trailingAnchor.constraint(equalTo: footer.trailingAnchor, constant: -12),
            buttonStack.centerYAnchor.constraint(equalTo: footer.centerYAnchor),
        ])

        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)

        if let destination {
            webView.load(URLRequest(url: destination))
        } else if nh {
            if let url = URL(string: nhURL + "login") {
                webView.load(URLRequest(url: url))
            }
        } else {
            finishButton.isEnabled = true
            if let url = URL(string: forumsURL + "index.php?act=Login") {
                webView.load(URLRequest(url: url))
            }
        }
    }

    private func setFinishLabel(_ text: String) {
        let onPrimary = rgbColor(dark ? 0x0d0e13 : 0xffffff)
        finishButton.title = text
        finishButton.attributedTitle = NSAttributedString(
            string: text,
            attributes: [
                .foregroundColor: onPrimary,
                .font: NSFont.systemFont(ofSize: 13, weight: .semibold),
            ]
        )
    }

    private func closeWindow() {
        closing = true
        window.close()
    }

    @objc private func handleCancel() {
        closeWindow()
    }

    @objc private func handleBack() {
        if webView.canGoBack {
            webView.goBack()
        }
    }

    @objc private func handleReload() {
        webView.reload()
    }

    private func complete(_ payload: [String: Any]) {
        if closing { return }
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              data.count <= 8192
        else {
            statusLabel.stringValue = "Could not encode sign-in session."
            return
        }
        outputData = data
        exitCode = 0
        closeWindow()
    }

    @objc private func handleContinueForum() {
        finishButton.isEnabled = false
        let store = webView.configuration.websiteDataStore.httpCookieStore
        store.getAllCookies { [weak self] cookies in
            Task { @MainActor in
                guard let self, !self.closing else { return }
                if self.forumSession == nil {
                    var pair = [String: HTTPCookie]()
                    for cookie in cookies {
                        let domain = cookie.domain.lowercased()
                        if (domain == "e-hentai.org" || domain == ".e-hentai.org"
                            || domain.hasSuffix(".e-hentai.org"))
                            && (cookie.name == "ipb_member_id" || cookie.name == "ipb_pass_hash")
                        {
                            pair[cookie.name] = cookie
                        }
                    }
                    guard pair.count == 2 else {
                        self.statusLabel.stringValue = "Complete forum sign-in in this window first."
                        self.finishButton.isEnabled = true
                        return
                    }
                    var values = [String]()
                    var expiry = Int64.max
                    var sharedCookies = [HTTPCookie]()
                    for name in ["ipb_member_id", "ipb_pass_hash"] {
                        guard let cookie = pair[name] else {
                            self.finishButton.isEnabled = true
                            return
                        }
                        let val = cookie.value.trimmingCharacters(in: .whitespacesAndNewlines)
                        if val.isEmpty || cookie.value.contains(";") {
                            self.statusLabel.stringValue = "Complete forum sign-in in this window first."
                            self.finishButton.isEnabled = true
                            return
                        }
                        if !cookie.isSessionOnly, let exp = cookie.expiresDate {
                            expiry = min(expiry, Int64(exp.timeIntervalSince1970))
                        }
                        values.append("\(name)=\(cookie.value)")
                        var props: [HTTPCookiePropertyKey: Any] = [
                            .name: name,
                            .value: cookie.value,
                            .domain: "exhentai.org",
                            .path: "/",
                            .secure: "TRUE",
                        ]
                        props[HTTPCookiePropertyKey("HttpOnly")] = "TRUE"
                        if let exp = cookie.expiresDate {
                            props[.expires] = exp
                        }
                        if let shared = HTTPCookie(properties: props) {
                            sharedCookies.append(shared)
                        }
                    }
                    var session: [String: Any] = ["cookie": values.joined(separator: "; ")]
                    if expiry != Int64.max {
                        session["expires_at"] = expiry
                    }
                    self.forumSession = session
                    self.setFinishLabel("Use this account in Koma")
                    self.visitingEx = true
                    Task { @MainActor in
                        for shared in sharedCookies {
                            await store.setCookie(shared)
                        }
                        guard !self.closing else { return }
                        if let url = URL(string: exURL) {
                            self.webView.load(URLRequest(url: url))
                        }
                    }
                    return
                }
                var session = self.forumSession ?? [:]
                for cookie in cookies {
                    let domain = cookie.domain.lowercased()
                    if (domain == "exhentai.org" || domain == ".exhentai.org")
                        && cookie.name == "igneous"
                    {
                        let val = cookie.value.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !val.isEmpty && !cookie.value.contains(";") {
                            if let base = session["cookie"] as? String {
                                session["cookie"] = base + "; igneous=" + cookie.value
                            }
                            break
                        }
                    }
                }
                self.complete(session)
            }
        }
    }

    func userContentController(
        _ userContentController: WKUserContentController,
        didReceive message: WKScriptMessage
    ) {
        guard !closing,
              nh,
              destination == nil,
              message.name == "komaAuth",
              message.frameInfo.isMainFrame,
              let current = webView.url?.absoluteString,
              allowed(current),
              let body = message.body as? [String: Any],
              let access = body["access_token"] as? String,
              let refresh = body["refresh_token"] as? String,
              !access.isEmpty,
              !refresh.isEmpty
        else {
            return
        }
        complete(["access_token": access, "refresh_token": refresh])
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationAction: WKNavigationAction,
        decisionHandler: @escaping @MainActor @Sendable (WKNavigationActionPolicy) -> Void
    ) {
        guard let url = navigationAction.request.url else {
            decisionHandler(.cancel)
            return
        }
        let address = url.absoluteString
        let isMainFrame = navigationAction.targetFrame?.isMainFrame ?? true
        if !isMainFrame {
            if destination != nil
                && !allowed(address)
                && !address.hasPrefix("https://challenges.cloudflare.com/")
            {
                decisionHandler(.cancel)
                return
            }
            decisionHandler(.allow)
            return
        }
        if !allowed(address) {
            statusLabel.stringValue =
                destination == nil
                ? "This page is outside the selected sign-in service."
                : "This page is outside the selected provider."
            decisionHandler(.cancel)
            return
        }
        if let host = url.host {
            statusLabel.stringValue = "\(lifetime)  ·  https://\(host)"
        }
        decisionHandler(.allow)
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationResponse: WKNavigationResponse,
        decisionHandler: @escaping @MainActor @Sendable (WKNavigationResponsePolicy) -> Void
    ) {
        if !navigationResponse.canShowMIMEType {
            decisionHandler(.cancel)
            return
        }
        decisionHandler(.allow)
    }

    func webView(
        _ webView: WKWebView,
        createWebViewWith configuration: WKWebViewConfiguration,
        for navigationAction: WKNavigationAction,
        windowFeatures: WKWindowFeatures
    ) -> WKWebView? {
        nil
    }

    func webView(
        _ webView: WKWebView,
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping @MainActor @Sendable (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        let method = challenge.protectionSpace.authenticationMethod
        if method == NSURLAuthenticationMethodServerTrust {
            completionHandler(.performDefaultHandling, nil)
        } else if challenge.protectionSpace.isProxy() {
            refusedProxy = true
            completionHandler(.cancelAuthenticationChallenge, nil)
            showRefusedProxy()
        } else if destination != nil {
            completionHandler(.cancelAuthenticationChallenge, nil)
        } else {
            // Default handling would look for a password or certificate in the Keychain.
            completionHandler(.useCredential, nil)
        }
    }

    // Without a key from here, WebKit keeps one for web cryptography in the Keychain.
    // Newer systems ask the data store's delegate, older ones the navigation delegate.
    @objc(webCryptoMasterKey:)
    func webCryptoMasterKey(_ answer: @escaping (Data) -> Void) {
        answer(webCryptoKey)
    }

    @objc(_webCryptoMasterKeyForWebView:)
    func webCryptoMasterKey(for webView: WKWebView) -> Data {
        webCryptoKey
    }

    @available(macOS 12.0, *)
    func webView(
        _ webView: WKWebView,
        requestMediaCapturePermissionFor origin: WKSecurityOrigin,
        initiatedByFrame frame: WKFrameInfo,
        type: WKMediaCaptureType,
        decisionHandler: @escaping @MainActor @Sendable (WKPermissionDecision) -> Void
    ) {
        decisionHandler(.deny)
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        guard !closing else { return }
        if destination != nil {
            backButton.isEnabled = webView.canGoBack
            reloadButton.isEnabled = true
            return
        }
        if forumSession != nil && webView.url?.host == "exhentai.org" {
            webView.evaluateJavaScript(exOpensScript) { [weak self] found, _ in
                guard let self, !self.closing else { return }
                self.visitingEx = false
                self.finishButton.isEnabled = true
                self.statusLabel.stringValue = found as? Bool == true ? exOpens : exClosed
            }
        }
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        handleLoadFailure(error)
    }

    func webView(
        _ webView: WKWebView,
        didFailProvisionalNavigation navigation: WKNavigation!,
        withError error: Error
    ) {
        handleLoadFailure(error)
    }

    private func showRefusedProxy() {
        guard !closing else { return }
        if destination != nil {
            backButton.isEnabled = webView.canGoBack
            reloadButton.isEnabled = true
        } else if forumSession != nil {
            visitingEx = false
            finishButton.isEnabled = true
        }
        statusLabel.stringValue = proxyRefused
    }

    private func handleLoadFailure(_ error: Error) {
        guard !closing else { return }
        if refusedProxy {
            refusedProxy = false
            showRefusedProxy()
            return
        }
        let nsError = error as NSError
        if nsError.domain == NSURLErrorDomain && nsError.code == NSURLErrorCancelled {
            return
        }
        if destination != nil {
            backButton.isEnabled = webView.canGoBack
            reloadButton.isEnabled = true
            statusLabel.stringValue = "Could not open the provider. Reload or return to Koma."
        } else if forumSession != nil {
            visitingEx = false
            finishButton.isEnabled = true
            statusLabel.stringValue = "Could not reach ExHentai. Koma checks it again after you finish."
        } else {
            statusLabel.stringValue =
                "Could not open the provider. Reload the page or cancel and try again."
        }
    }

    func windowWillClose(_ notification: Notification) {
        closing = true
        NSApp.stop(nil)
    }

    func finalizeAndExit() -> Never {
        if destination != nil {
            Darwin._exit(exitCode == 2 ? 2 : 0)
        }
        if exitCode == 0, let data = outputData {
            writeAllStdout(data)
            Darwin._exit(0)
        }
        Darwin._exit(exitCode)
    }
}

let args = Array(CommandLine.arguments.dropFirst())
guard isatty(STDIN_FILENO) == 0,
      isatty(STDOUT_FILENO) == 0,
      args.count == 3,
      args[2] == "dark" || args[2] == "light"
else {
    Darwin._exit(4)
}

let viewing = args[0] == "view" && args[1] == "isolated"
if !viewing {
    guard (args[0] == "nhentai" || args[0] == "forum")
        && (args[1] == "remember" || args[1] == "once")
    else {
        Darwin._exit(4)
    }
}

let page: URL? = viewing ? readDestination() : nil
if viewing && page == nil {
    Darwin._exit(4)
}

startParentWatchdog()

MainActor.assumeIsolated {
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    let controller = SignInController(
        nh: args[0] == "nhentai",
        remember: args[1] == "remember",
        dark: args[2] == "dark",
        destination: page
    )
    app.delegate = controller
    app.run()
    controller.finalizeAndExit()
}
