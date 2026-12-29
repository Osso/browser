import AppKit
import WebKit

@main
@MainActor
struct Smoke {
    static func main() throws {
        let args = CommandLine.arguments
        if args.dropFirst().elementsEqual(["--help"]) {
            print("Usage: Smoke SESSION FIRST_URL")
            return
        }
        guard args.count == 3, let first = URL(string: args[2]), first.host == "127.0.0.1" else { exit(2) }
        let second = first.deletingLastPathComponent().appendingPathComponent("second")
        let file = URL(fileURLWithPath: args[1])
        let restored = try Session.load(from: file)
        let expected = Session(urls: [first, second], selected: 1)
        if let saved = restored { precondition(saved == expected, "wrong saved session") }
        let app = NSApplication.shared
        let browser = Browser(sessionFile: file)
        app.setActivationPolicy(.regular)
        app.delegate = browser
        var step = restored == nil ? 0 : 6
        func enter(_ url: URL) {
            browser.focusAddress()
            browser.chrome.address.stringValue = url.absoluteString
            browser.navigate()
        }
        browser.onLoad = { page in
            guard page === browser.current else { return }
            page.evaluateJavaScript("document.title") { title, error in
                precondition(error == nil, "cannot read page title: \(String(describing: error))")
                loaded(page, title as? String)
            }
        }
        func loaded(_ page: WKWebView, _ title: String?) {
            let isFirst = [0, 2, 4, 7].contains(step)
            precondition(page.url == (isFirst ? first : second), "wrong URL at step \(step)")
            precondition(title == (isFirst ? "First" : "Second"), "step \(step): \(String(describing: title))")
            print("step \(step): \(title!)")
            step += 1
            switch step {
            case 1: enter(second)
            case 2: browser.back()
            case 3: browser.forward()
            case 4: browser.back()
            case 5:
                browser.newTab()
                enter(second)
            case 6:
                precondition(browser.session == expected)
                app.terminate(nil)
            case 7:
                precondition(browser.session == expected)
                browser.select(0)
            case 8:
                browser.select(1)
                browser.reload()
            case 9:
                browser.newTab()
                browser.closeTab()
                precondition(browser.session == expected)
                capture(browser.chrome)
                app.terminate(nil)
            default: fatalError("unexpected navigation")
            }
        }
        if restored == nil { DispatchQueue.main.async { enter(first) } }
        withExtendedLifetime(browser) { app.run() }
    }

    static func capture(_ chrome: Chrome) {
        let root = chrome.content.window!.contentView!
        root.layoutSubtreeIfNeeded()
        precondition(chrome.content.bounds.width > 500 && chrome.content.bounds.height > 300)
        let bitmap = root.bitmapImageRepForCachingDisplay(in: root.bounds)!
        root.cacheDisplay(in: root.bounds, to: bitmap)
        let png = bitmap.representation(using: .png, properties: [:])!
        try! png.write(to: URL(fileURLWithPath: "target/mac/smoke.png"))
    }
}
