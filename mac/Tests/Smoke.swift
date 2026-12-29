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
                capture(browser, second)
            default: fatalError("unexpected navigation")
            }
        }
        if restored == nil { DispatchQueue.main.async { enter(first) } }
        withExtendedLifetime(browser) { app.run() }
    }

    static func capture(_ browser: Browser, _ second: URL) {
        let chrome = browser.chrome
        let root = browser.window.contentView!
        root.layoutSubtreeIfNeeded()
        let page = browser.current
        let frame = page.convert(page.bounds, to: root)
        precondition(frame.width > 500 && frame.height > 300)
        precondition(chrome.address.stringValue == second.absoluteString, "stale address")
        let rows = chrome.list.arrangedSubviews
        precondition(rows.count == 3, "expected two tabs and add button")
        for (i, row) in rows.enumerated() {
            let rect = row.convert(row.bounds, to: root)
            let top = root.bounds.maxY - rect.maxY
            precondition(abs(top - CGFloat(i * 32)) < 3, "row \(i) starts at \(top)")
        }
        for button in [chrome.back, chrome.forward, chrome.address] as [NSView] {
            let rect = button.convert(button.bounds, to: root)
            precondition(root.bounds.contains(rect) && rect.minY >= frame.maxY, "clipped control \(rect)")
        }
        // AppKit's view cache does not contain the remote WebKit compositor surface.
        page.takeSnapshot(with: nil) { image, error in
            guard let image, let data = image.tiffRepresentation,
                  let pixels = NSBitmapImageRep(data: data) else {
                fatalError("WebKit capture: \(String(describing: error))")
            }
            let center = pixels.colorAt(x: pixels.pixelsWide / 2, y: pixels.pixelsHigh / 2)!.usingColorSpace(.sRGB)!
            precondition(abs(center.redComponent - 0.502) < 0.04 && abs(center.greenComponent - 0.816) < 0.04
                && abs(center.blueComponent - 0.627) < 0.04, "wrong page color: \(center)")
            let bitmap = root.bitmapImageRepForCachingDisplay(in: root.bounds)!
            root.cacheDisplay(in: root.bounds, to: bitmap)
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
            image.draw(in: frame)
            NSGraphicsContext.restoreGraphicsState()
            let png = bitmap.representation(using: .png, properties: [:])!
            try! png.write(to: URL(fileURLWithPath: "target/mac/smoke.png"))
            NSApp.terminate(nil)
        }
    }
}
