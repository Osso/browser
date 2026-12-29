import Foundation

struct Session: Codable, Equatable {
    let urls: [URL]
    let selected: Int

    init(urls: [URL], selected: Int) {
        self.urls = urls
        self.selected = selected
    }

    static func load(from file: URL) throws -> Session? {
        guard file.isFileURL else { throw SessionError.notFileURL(file) }

        let data: Data
        do {
            data = try Data(contentsOf: file)
        } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
            return nil
        }

        let session = try JSONDecoder().decode(Session.self, from: data)
        try session.validate()
        return session
    }

    func save(to file: URL) throws {
        guard file.isFileURL else { throw SessionError.notFileURL(file) }
        try validate()
        let data = try JSONEncoder().encode(self)

        let manager = FileManager.default
        let parent = file.deletingLastPathComponent()
        if !manager.fileExists(atPath: parent.path) {
            try manager.createDirectory(
                at: parent,
                withIntermediateDirectories: true,
                attributes: [.posixPermissions: 0o700]
            )
        }
        try data.write(to: file, options: .atomic)
    }

    static func address(_ input: String) -> URL? {
        let text = input.trimmingCharacters(in: .whitespacesAndNewlines)
        let forbidden = CharacterSet.whitespacesAndNewlines.union(.controlCharacters)
        guard !text.isEmpty, text.rangeOfCharacter(from: forbidden) == nil,
              !text.contains("\\"),
              text.range(of: "%(?![0-9A-Fa-f]{2})", options: .regularExpression) == nil
        else { return nil }

        let lower = text.lowercased()
        let url: URL?
        if lower.hasPrefix("http:") || lower.hasPrefix("https:") || lower.hasPrefix("about:") {
            url = URL(string: text)
        } else {
            url = bareAddress(text)
        }
        guard let url = url, isAllowed(url) else { return nil }
        return url
    }

    private static func bareAddress(_ text: String) -> URL? {
        let authority = text.prefix { !"/?#".contains($0) }
        let parts = authority.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false)
        guard let host = parts.first, !host.isEmpty, !authority.contains("@") else { return nil }

        let localhost = host.lowercased() == "localhost"
        if parts.count == 2 {
            let port = parts[1]
            guard localhost || host.contains("."), !port.isEmpty,
                  port.utf8.allSatisfy({ (48...57).contains($0) })
            else { return nil }
        }
        let scheme = localhost && parts.count == 2 ? "http" : "https"
        return URL(string: "\(scheme)://\(text)")
    }

    private static func isAllowed(_ url: URL) -> Bool {
        guard url.baseURL == nil else { return false }
        switch url.scheme?.lowercased() {
        case "about":
            return url.absoluteString.dropFirst("about:".count) == "blank"
        case "http", "https":
            guard let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
                  let host = parts.host, !host.isEmpty
            else { return false }
            if let port = parts.port {
                return (0...65_535).contains(port)
            }
            return parts.rangeOfPort == nil
        default:
            return false
        }
    }

    private func validate() throws {
        guard !urls.isEmpty else { throw SessionError.empty }
        guard urls.indices.contains(selected) else { throw SessionError.invalidSelection(selected) }
        if let index = urls.firstIndex(where: { !Self.isAllowed($0) }) {
            throw SessionError.invalidAddress(index)
        }
    }
}

private enum SessionError: LocalizedError {
    case notFileURL(URL)
    case empty
    case invalidSelection(Int)
    case invalidAddress(Int)

    var errorDescription: String? {
        switch self {
        case .notFileURL(let url):
            return "Expected a file URL for the browser session, got \(url.absoluteString)."
        case .empty:
            return "The browser session has no tabs."
        case .invalidSelection(let index):
            return "The selected tab index (\(index)) is outside the browser session."
        case .invalidAddress(let index):
            return "Tab at index \(index) must have a valid HTTP or HTTPS address, or about:blank."
        }
    }
}
