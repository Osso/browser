import AppKit

@MainActor
final class Chrome: NSObject {
    let content = NSView()
    let address = NSTextField()
    let back = NSButton()
    let forward = NSButton()
    private let error = NSTextField(wrappingLabelWithString: "")
    private final class TopAlignedClip: NSClipView {
        override var isFlipped: Bool { true }
    }

    let list = NSStackView()
    private let scroll = NSScrollView()
    private weak var browser: Browser?

    func install(in window: NSWindow, browser: Browser) {
        self.browser = browser
        installMenu(browser)
        let root = NSView()
        window.contentView = root
        window.backgroundColor = NSColor(white: 0.15, alpha: 1)
        let bar = navigationBar(browser)
        list.orientation = .vertical
        list.alignment = .leading
        list.spacing = 2
        scroll.contentView = TopAlignedClip()
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.drawsBackground = false
        scroll.documentView = list
        list.translatesAutoresizingMaskIntoConstraints = false
        error.textColor = .systemOrange
        error.isHidden = true
        let right = NSStackView(views: [bar, error, content])
        right.orientation = .vertical
        right.alignment = .leading
        for view in right.arrangedSubviews {
            view.widthAnchor.constraint(equalTo: right.widthAnchor).isActive = true
        }
        right.spacing = 0
        for view in [scroll, right] as [NSView] {
            root.addSubview(view)
            view.translatesAutoresizingMaskIntoConstraints = false
            view.topAnchor.constraint(equalTo: root.topAnchor).isActive = true
            view.bottomAnchor.constraint(equalTo: root.bottomAnchor).isActive = true
        }
        NSLayoutConstraint.activate([
            scroll.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            scroll.widthAnchor.constraint(equalToConstant: 203),
            list.leadingAnchor.constraint(equalTo: scroll.contentView.leadingAnchor),
            list.topAnchor.constraint(equalTo: scroll.contentView.topAnchor),
            list.widthAnchor.constraint(equalTo: scroll.contentView.widthAnchor),
            right.leadingAnchor.constraint(equalTo: scroll.trailingAnchor),
            right.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            bar.heightAnchor.constraint(equalToConstant: 40)
        ])
    }

    private func navigationBar(_ browser: Browser) -> NSStackView {
        configure(back, "arrow.left", "Back", #selector(Browser.back))
        configure(forward, "arrow.right", "Forward", #selector(Browser.forward))
        let reload = NSButton()
        configure(reload, "arrow.clockwise", "Reload", #selector(Browser.reload))
        address.placeholderString = "Enter address"
        address.setAccessibilityLabel("Address")
        address.bezelStyle = .roundedBezel
        address.target = browser
        address.action = #selector(Browser.navigate)
        (address.cell as? NSTextFieldCell)?.sendsActionOnEndEditing = false
        address.setContentHuggingPriority(.defaultLow, for: .horizontal)
        address.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let bar = NSStackView(views: [back, forward, reload, address])
        bar.edgeInsets = NSEdgeInsets(top: 0, left: 10, bottom: 0, right: 10)
        bar.alignment = .centerY
        return bar
    }

    private func configure(_ button: NSButton, _ symbol: String, _ label: String, _ action: Selector) {
        button.title = ""
        button.image = NSImage(systemSymbolName: symbol, accessibilityDescription: label)
        button.isBordered = false
        button.toolTip = label
        button.setAccessibilityLabel(label)
        button.target = browser
        button.action = action
        button.widthAnchor.constraint(equalToConstant: 24).isActive = true
    }

    func showError(_ message: String?) {
        error.stringValue = message ?? ""
        error.isHidden = message == nil
    }

    func showTabs(_ titles: [String], selected: Int) {
        list.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for (index, title) in titles.enumerated() {
            let button = NSButton(title: title, target: self, action: #selector(pick(_:)))
            button.tag = index
            button.isBordered = false
            button.alignment = .left
            button.cell?.lineBreakMode = .byTruncatingTail
            button.toolTip = title
            button.image = NSImage(systemSymbolName: "globe", accessibilityDescription: nil)
            button.imagePosition = .imageLeading
            button.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            let row = NSStackView(views: [button])
            row.edgeInsets = NSEdgeInsets(top: 0, left: 8, bottom: 0, right: 4)
            if index == selected {
                row.wantsLayer = true
                row.layer?.backgroundColor = NSColor.controlAccentColor.withAlphaComponent(0.35).cgColor
                let close = NSButton()
                configure(close, "xmark", "Close tab", #selector(Browser.closeTab))
                row.addArrangedSubview(close)
            }
            addRow(row)
        }
        let add = NSButton()
        configure(add, "plus", "New tab", #selector(Browser.newTab))
        let row = NSStackView()
        row.distribution = .gravityAreas
        row.setViews([add], in: .center)
        addRow(row)
        list.layoutSubtreeIfNeeded()
        if list.arrangedSubviews.indices.contains(selected) {
            let active = list.arrangedSubviews[selected]
            active.scrollToVisible(active.bounds)
        }
    }

    private func addRow(_ row: NSStackView) {
        list.addArrangedSubview(row)
        row.widthAnchor.constraint(equalTo: list.widthAnchor).isActive = true
        row.heightAnchor.constraint(equalToConstant: 30).isActive = true
    }

    @objc private func pick(_ sender: NSButton) { browser?.select(sender.tag) }

    private func installMenu(_ browser: Browser) {
        let main = NSMenu()
        func menu(_ title: String) -> NSMenu {
            let item = main.addItem(withTitle: title, action: nil, keyEquivalent: "")
            let submenu = NSMenu(title: title)
            item.submenu = submenu
            return submenu
        }
        menu("Browser").addItem(withTitle: "Quit Browser", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        let tabs = menu("Tabs")
        let actions = [
            ("New tab", #selector(Browser.newTab), "t"), ("Close tab", #selector(Browser.closeTab), "w"),
            ("Enter address", #selector(Browser.focusAddress), "l"), ("Reload", #selector(Browser.reload), "r"),
            ("Back", #selector(Browser.back), "["), ("Forward", #selector(Browser.forward), "]")
        ]
        for (title, selector, key) in actions {
            tabs.addItem(withTitle: title, action: selector, keyEquivalent: key).target = browser
        }
        let edit = menu("Edit")
        for (title, action, key) in [("Cut", "cut:", "x"), ("Copy", "copy:", "c"),
                                    ("Paste", "paste:", "v"), ("Select All", "selectAll:", "a")] {
            edit.addItem(withTitle: title, action: NSSelectorFromString(action), keyEquivalent: key)
        }
        NSApp.mainMenu = main
    }
}
