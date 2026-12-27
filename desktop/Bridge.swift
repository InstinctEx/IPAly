import Foundation

struct Device: Decodable, Identifiable {
    let id, name, version: String
    var label: String { "\(name) · \(version) · …\(id.suffix(6))" }
}
struct Inspection: Decodable {
    struct Info: Decodable {
        let display_name, name, bundle_id, version, minimum_os, build: String?
    }
    struct Component: Decodable {
        let info: Info
        let path: String
        var title: String { info.display_name ?? info.name ?? path }
    }
    struct Inventory: Decodable {
        let app: Component
        let extensions: [Component]
        let frameworks, libraries: [String]
    }
    struct Plan: Decodable {
        let ids_requested, warnings: [String]
        let new_registrations_max: Int?
        let profile_warning_paths: [String: String]
        func visibleWarnings(removing paths: Set<String>) -> [String] {
            warnings.enumerated().compactMap { index, warning in
                if let path = profile_warning_paths[String(index)], paths.contains(path) { return nil }
                return warning
            }
        }
    }
    let inventory: Inventory
    let plan: Plan
    let inspection_ms: Double
}
struct Review: Decodable {
    let team, digest, input_digest, bundle_id: String
    let removed: [String]
    let new_registrations: Int
    let expires: TimeInterval
}
struct Schedule: Decodable { let enabled: Bool }
struct Recipe: Decodable, Identifiable {
    struct Choices: Decodable {
        let separate, remove_extensions: Bool
        let remove_paths: [String]
        let auto_renew: Bool?
        var policy: String {
            if !remove_paths.isEmpty { return "Remove " + remove_paths.map { URL(fileURLWithPath: $0).lastPathComponent }.joined(separator: ", ") }
            return remove_extensions ? "Remove all" : (separate ? "Separate profiles" : "Main only")
        }
    }
    let key, bundle_id, device, team: String
    let options: Choices
    let paused: Bool
    let libraries: [String]
    let expires: TimeInterval
    var id: String { key }
}
struct Failure: LocalizedError {
    let errorDescription: String?
    init(_ text: String) { errorDescription = text }
}

// The helper only accepts paths and public identity fingerprints. No shell, secrets or terminal.
struct Bridge: Sendable {
    let executable: URL
    init(executable: URL = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/ipaly-cli")) {
        self.executable = executable
    }
    private static func drain(_ pipe: Pipe, limit: Int) throws -> Data {
        var result = Data()
        while let chunk = try pipe.fileHandleForReading.read(upToCount: 65536), !chunk.isEmpty {
            result.append(chunk.prefix(max(0, limit + 1 - result.count)))
        }
        return result
    }
    // A single cooperative executor thread cannot safely do two blocking reads.
    private static func readPipe(_ pipe: Pipe, limit: Int) async throws -> Data {
        try await withCheckedThrowingContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                continuation.resume(with: Result { try drain(pipe, limit: limit) })
            }
        }
    }

    @discardableResult
    func run(_ arguments: [String]) async throws -> Data {
        let process = Process(), output = Pipe(), errors = Pipe()
        process.executableURL = executable
        process.arguments = arguments
        var environment = ProcessInfo.processInfo.environment
        environment["PATH"] = "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin"
        process.environment = environment
        process.standardOutput = output
        process.standardError = errors
        process.standardInput = FileHandle.nullDevice
        let (exits, completion) = AsyncStream<Int32>.makeStream()
        process.terminationHandler = { finished in
            completion.yield(finished.terminationStatus)
            completion.finish()
        }
        try process.run()
        let limit = 32 * 1024 * 1024
        // Both pipes must drain while the process runs. Blocking reads stay off the UI thread.
        async let errorBytes = Self.readPipe(errors, limit: 4096)
        let bytes = try await Self.readPipe(output, limit: limit)
        let message = try await errorBytes
        var iterator = exits.makeAsyncIterator()
        guard await iterator.next() == 0 else {
            let text = String(decoding: message, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
            throw Failure(text.isEmpty ? "The helper stopped unexpectedly. Check the device and retry." : text)
        }
        guard bytes.count <= limit else { throw Failure("Result too large to display.") }
        return bytes
    }
    func read<T: Decodable & Sendable>(_ args: [String]) async throws -> T {
        try JSONDecoder().decode(T.self, from: await run(args))
    }
}

struct Receipt: Decodable {
    let installed_app: String?
    let preparation_ms, signing_ms, installation_ms: Double?
    let expires: TimeInterval
    let warning: String?
    var summary: String {
        var lines = [String]()
        if let n = preparation_ms { lines.append(String(format: "Preparation %.0f ms", n)) }
        if let n = signing_ms { lines.append(String(format: "Signing %.0f ms", n)) }
        if let n = installation_ms, n > 0 { lines.append(String(format: installed_app == nil ? "Transfer + install %.0f ms" : "Install %.0f ms", n)) }
        lines.append("Expires \(Date(timeIntervalSince1970: expires).formatted())")
        return lines.joined(separator: "  ·  ")
    }
}
