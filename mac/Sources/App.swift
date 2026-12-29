import AppKit

@main
struct App {
    @MainActor static func main() {
        do {
            let file = try sessionFile(Array(CommandLine.arguments.dropFirst()))
            let app = NSApplication.shared
            let browser = Browser(sessionFile: file)
            app.setActivationPolicy(.regular)
            app.delegate = browser
            withExtendedLifetime(browser) { app.run() }
        } catch {
            fputs("Browser: \(error.localizedDescription)\n", stderr)
            exit(1)
        }
    }

    static func sessionFile(_ arguments: [String]) throws -> URL {
        let usage = "Usage: Browser [--session-file PATH] [--help]"
        if arguments == ["--help"] {
            print(usage)
            exit(0)
        }
        if arguments.isEmpty {
            let support = try FileManager.default.url(for: .applicationSupportDirectory,
                in: .userDomainMask, appropriateFor: nil, create: false)
            return support.appendingPathComponent("OssoBrowser/session.json")
        }
        guard arguments.count == 2, arguments[0] == "--session-file",
              !arguments[1].isEmpty, !arguments[1].hasPrefix("--") else {
            throw NSError(domain: "Browser", code: 1, userInfo: [NSLocalizedDescriptionKey: usage])
        }
        return URL(fileURLWithPath: arguments[1])
    }
}
