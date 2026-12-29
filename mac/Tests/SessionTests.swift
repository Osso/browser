import Foundation

@main
private enum SessionTests {
    static func main() throws {
        try testAddresses()

        let manager = FileManager.default
        let root = manager.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try manager.createDirectory(at: root, withIntermediateDirectories: false)
        defer {
            do {
                try manager.removeItem(at: root)
            } catch {
                print("Could not remove session test directory: \(error)")
            }
        }
        try testRoundTrip(in: root)
        try testInvalidSessions(in: root)
        try testFileErrors(in: root)
    }

    private static func testAddresses() throws {
        let valid = [
            (" \nexample.com/path?q=1\t", "https://example.com/path?q=1"),
            ("example.com:8443/path", "https://example.com:8443/path"),
            ("example.com/?next=https://other.example", "https://example.com/?next=https://other.example"),
            ("localhost:8080/path", "http://localhost:8080/path"),
            ("http://example.com", "http://example.com"),
            ("https://[::1]:8443/", "https://[::1]:8443/"),
            ("about:blank", "about:blank"),
        ]
        for (input, expected) in valid {
            try expect(Session.address(input)?.absoluteString == expected, "Expected \(expected) for \(input)")
        }

        let invalid = [
            "", " \n", "not a URL", "/tmp/index.html", "//example.com", "https://", "https:example.com",
            "https://example.com/%broken", "https://example.com/a b", "https://example.com:65536",
            "localhost:", "localhost:abc", "localhost:8080@example.com", "file:///tmp/index.html",
            "javascript:alert(1)", "javascript:80", "ftp://example.com", "custom.scheme://example.com",
            "about:config", "about:blank#fragment",
        ]
        for input in invalid {
            try expect(Session.address(input) == nil, "Accepted invalid address: \(input)")
        }
    }

    private static func testRoundTrip(in root: URL) throws {
        let parent = root.appendingPathComponent("new", isDirectory: true)
        let file = parent.appendingPathComponent("session.json")
        try expect(try Session.load(from: file) == nil, "A missing session must load as nil")

        let initial = Session(urls: [try url("about:blank"), try url("https://example.com")], selected: 1)
        try initial.save(to: file)
        try expect(try Session.load(from: file) == initial, "Round trip must preserve tabs and selection")
        let attributes = try FileManager.default.attributesOfItem(atPath: parent.path)
        try expect((attributes[.posixPermissions] as? NSNumber)?.intValue == 0o700, "New parent must be private")

        let replacement = Session(urls: [try url("http://localhost:8080/")], selected: 0)
        try replacement.save(to: file)
        try expect(try Session.load(from: file) == replacement, "Save must replace the previous session")
        try expectThrows("An invalid save must throw") {
            try Session(urls: [], selected: 0).save(to: file)
        }
        try expect(try Session.load(from: file) == replacement, "Invalid save must preserve the previous session")
    }

    private static func testInvalidSessions(in root: URL) throws {
        let file = root.appendingPathComponent("invalid.json")
        try Data("{not JSON".utf8).write(to: file)
        try expectThrows("Corrupt JSON must not load as nil") {
            _ = try Session.load(from: file)
        }

        let blank = try url("about:blank")
        let invalid = [
            Session(urls: [], selected: 0),
            Session(urls: [blank], selected: -1),
            Session(urls: [blank], selected: 1),
            Session(urls: [blank, URL(fileURLWithPath: "/tmp/index.html")], selected: 0),
            Session(urls: [try url("javascript:alert(1)")], selected: 0),
            Session(urls: [try url("about:config")], selected: 0),
            Session(urls: [try url("relative/path")], selected: 0),
            Session(urls: [try url("https:example.com")], selected: 0),
        ]
        for session in invalid {
            try JSONEncoder().encode(session).write(to: file)
            try expectThrows("Invalid session must not load: \(session)") {
                _ = try Session.load(from: file)
            }
            try expectThrows("Invalid session must not save: \(session)") {
                try session.save(to: file)
            }
        }
    }

    private static func testFileErrors(in root: URL) throws {
        try expectThrows("Reading a directory must not return nil") {
            _ = try Session.load(from: root)
        }

        let ordinaryFile = root.appendingPathComponent("ordinary-file")
        try Data().write(to: ordinaryFile)
        let session = Session(urls: [try url("about:blank")], selected: 0)
        try expectThrows("Saving under a regular file must throw") {
            try session.save(to: ordinaryFile.appendingPathComponent("session.json"))
        }
    }

    private static func url(_ text: String) throws -> URL {
        guard let url = URL(string: text) else { throw Failure(message: "Invalid test fixture: \(text)") }
        return url
    }

    private static func expect(_ condition: @autoclosure () throws -> Bool, _ message: String) throws {
        guard try condition() else { throw Failure(message: message) }
    }

    private static func expectThrows(_ message: String, _ operation: () throws -> Void) throws {
        do {
            try operation()
        } catch {
            return
        }
        throw Failure(message: message)
    }

    private struct Failure: Error, CustomStringConvertible {
        let message: String
        var description: String { message }
    }
}
