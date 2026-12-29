import AppKit
import WebKit

@MainActor
final class Browser: NSObject, NSApplicationDelegate, NSWindowDelegate, WKNavigationDelegate {
    let sessionFile: URL
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1180, height: 720),
        styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
    let chrome = Chrome()
    private let websiteData = WKWebsiteDataStore.nonPersistent()
    private var tabs: [Tab] = []
    private(set) var selected = 0
    var current: WKWebView { tabs[selected].page }
    var session: Session { Session(urls: tabs.map(\.address), selected: selected) }
    var onLoad: ((WKWebView) -> Void)?

    private struct Tab {
        let page: WKWebView
        var address: URL
        let titleObserver: NSKeyValueObservation
        let urlObserver: NSKeyValueObservation
    }

    init(sessionFile: URL) {
        self.sessionFile = sessionFile
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        do {
            let saved = try Session.load(from: sessionFile)
            window.delegate = self
            window.isReleasedWhenClosed = false
            window.minSize = NSSize(width: 650, height: 360)
            window.title = "Browser"
            window.appearance = NSAppearance(named: .darkAqua)
            window.center()
            chrome.install(in: window, browser: self)
            for url in saved?.urls ?? [Self.blank] { append(url) }
            select(saved?.selected ?? 0)
            window.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            if tabs[selected].address == Self.blank { focusAddress() }
        } catch {
            // Never replace an unreadable session with a blank window.
            NSAlert(error: error).runModal()
            NSApp.terminate(nil)
        }
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard !tabs.isEmpty else { return .terminateNow }
        do {
            try session.save(to: sessionFile)
            return .terminateNow
        } catch {
            NSAlert(error: error).runModal()
            return .terminateCancel
        }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        NSApp.terminate(nil)
        return false
    }

    private static let blank = URL(string: "about:blank")!

    private func append(_ url: URL) {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = websiteData
        let page = WKWebView(frame: chrome.content.bounds, configuration: config)
        page.autoresizingMask = [.width, .height]
        page.navigationDelegate = self
        // WebKit can publish the title after didFinish, or change the URL without a new load.
        let titleObserver = page.observe(\.title) { [weak self] _, _ in
            DispatchQueue.main.async { self?.updateControls() }
        }
        let urlObserver = page.observe(\.url) { [weak self] page, _ in
            DispatchQueue.main.async { self?.updateAddress(page) }
        }
        tabs.append(Tab(page: page, address: url, titleObserver: titleObserver, urlObserver: urlObserver))
    }

    @objc func newTab() {
        append(Self.blank)
        select(tabs.count - 1)
        focusAddress()
    }

    @objc func closeTab() {
        if tabs.count == 1 {
            NSApp.terminate(nil)
            return
        }
        let page = tabs.remove(at: selected).page
        page.navigationDelegate = nil
        page.stopLoading()
        page.removeFromSuperview()
        select(min(selected, tabs.count - 1))
    }

    func select(_ index: Int) {
        window.endEditing(for: chrome.address)
        selected = index
        let page = current
        chrome.content.subviews.forEach { $0.removeFromSuperview() }
        page.frame = chrome.content.bounds
        chrome.content.addSubview(page)
        window.makeFirstResponder(page)
        chrome.address.stringValue = tabs[index].address == Self.blank ? "" : tabs[index].address.absoluteString
        if page.url == nil && !page.isLoading && tabs[index].address != Self.blank {
            page.load(URLRequest(url: tabs[index].address))
        }
        updateControls()
    }

    @objc func focusAddress() { chrome.address.selectText(nil) }
    @objc func back() { current.goBack() }
    @objc func forward() { current.goForward() }
    @objc func reload() { current.reload() }

    @objc func navigate() {
        guard let url = Session.address(chrome.address.stringValue) else {
            chrome.showError("Enter an HTTP or HTTPS address.")
            return
        }
        window.makeFirstResponder(current)
        current.load(URLRequest(url: url))
    }

    private func updateControls() {
        let tab = tabs[selected]
        if chrome.address.currentEditor() == nil {
            chrome.address.stringValue = tab.address == Self.blank ? "" : tab.address.absoluteString
        }
        chrome.back.isEnabled = current.canGoBack
        chrome.forward.isEnabled = current.canGoForward
        chrome.showError(nil)
        chrome.showTabs(tabs.map { item in
            if let title = item.page.title, !title.isEmpty { return title }
            return item.address.host ?? "New tab"
        }, selected: selected)
        window.title = current.title ?? "Browser"
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        guard action.targetFrame?.isMainFrame != false else {
            decisionHandler(.allow)
            return
        }
        guard let url = action.request.url, url == Self.blank ||
                (["http", "https"].contains(url.scheme?.lowercased() ?? "") && url.host != nil) else {
            decisionHandler(.cancel)
            return
        }
        if action.targetFrame == nil {
            decisionHandler(.cancel)
            append(url)
            select(tabs.count - 1)
        } else {
            decisionHandler(.allow)
        }
    }

    private func updateAddress(_ webView: WKWebView) {
        guard let index = tabs.firstIndex(where: { $0.page === webView }), let url = webView.url else { return }
        tabs[index].address = url
        updateControls()
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        updateControls()
        onLoad?(webView)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!,
                 withError error: Error) {
        report(error, in: webView)
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        report(error, in: webView)
    }

    private func report(_ error: Error, in page: WKWebView) {
        if page === current && (error as NSError).code != NSURLErrorCancelled {
            chrome.showError(error.localizedDescription)
        }
    }
}
