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
struct Schedule: Decodable {
    let enabled: Bool
    let needs_repair: Bool?
    let last: CheckSummary?
    struct CheckSummary: Decodable {
        let checked_at: TimeInterval
        let refreshed, disconnected, failed, paused: Int
        var outcome: String {
            var labels = [String]()
            if refreshed > 0 { labels.append("\(refreshed) refreshed") }
            if disconnected > 0 { labels.append("\(disconnected) waiting for a device") }
            if failed > 0 { labels.append("\(failed) need attention") }
            if paused > 0 { labels.append("\(paused) paused") }
            return labels.isEmpty ? "No apps due" : labels.joined(separator: " · ")
        }
    }
}

struct DevelopmentApp: Decodable, Identifiable {
    let bundle_id, signer: String
    let build: String?
    var id: String { bundle_id }
}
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

    typealias Progress = @Sendable @MainActor (String) -> Void
    typealias TransferDecision = @Sendable @MainActor () -> Bool
    private struct InstallerEvent: Decodable, Sendable {
        let stage: String
        let percent: Int?
        var message: String? {
            guard stage == "transfer" || stage == "install" else { return nil }
            let label = stage == "transfer" ? "Copying to iPhone" : "Installing on iPhone"
            if let percent, (0...100).contains(percent) { return "\(label) · \(percent)%" }
            return label + "…"
        }
    }

    // Drain both streams concurrently. Limit diagnostics independently, so a
    // long transfer cannot crowd the final error out of the result.
    private static func diagnostics(_ pipe: Pipe, input: Pipe?, confirmTransfer: TransferDecision?, progress: Progress?) async throws -> Data {
        guard progress != nil || confirmTransfer != nil else { return try await readPipe(pipe, limit: 4096) }
        let (events, sender) = AsyncStream<InstallerEvent>.makeStream(bufferingPolicy: .bufferingNewest(4))
        let consumer = Task { @MainActor in
            for await event in events {
                if event.stage == "ready", let input, let confirmTransfer {
                    // This is the last safe cancellation point, before recipe
                    // pause or transfer. Never terminate the device installer.
                    let proceed = confirmTransfer()
                    try? input.fileHandleForWriting.write(contentsOf: Data([proceed ? 1 : 0]))
                    try? input.fileHandleForWriting.close()
                    if proceed { progress?("Copying to iPhone…") }
                } else if let status = event.message {
                    progress?(status)
                }
            }
        }
        let result: Data = await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                var message = Data(), line = Data()
                let prefix = Data("IPALY_PROGRESS ".utf8)
                while true {
                    let bytes = pipe.fileHandleForReading.availableData
                    if bytes.isEmpty { break }
                    for byte in bytes {
                        if byte != 10 {
                            if line.count < 4096 { line.append(byte) }
                            continue
                        }
                        if line.starts(with: prefix) {
                            if let event = try? JSONDecoder().decode(InstallerEvent.self, from: line.dropFirst(prefix.count)) {
                                sender.yield(event)
                            }
                        } else if message.count < 4096 {
                            message.append(line.prefix(4096 - message.count))
                            message.append(10)
                        }
                        line.removeAll(keepingCapacity: true)
                    }
                }
                if !line.starts(with: prefix) { message.append(line.prefix(max(0, 4096 - message.count))) }
                sender.finish()
                continuation.resume(returning: message)
            }
        }
        await consumer.value
        return result
    }

    @discardableResult
    func run(_ arguments: [String], confirmTransfer: TransferDecision? = nil, progress: Progress? = nil) async throws -> Data {
        let process = Process(), output = Pipe(), errors = Pipe()
        process.executableURL = executable
        process.arguments = arguments
        var environment = ProcessInfo.processInfo.environment
        environment["PATH"] = "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin"
        environment["IPALY_PROGRESS"] = progress == nil ? nil : "1"
        let input = confirmTransfer == nil ? nil : Pipe()
        environment["IPALY_TRANSFER_GATE"] = input == nil ? nil : "1"
        process.environment = environment
        process.standardOutput = output
        process.standardError = errors
        if let input { process.standardInput = input }
        else { process.standardInput = FileHandle.nullDevice }
        let (exits, completion) = AsyncStream<Int32>.makeStream()
        process.terminationHandler = { finished in
            completion.yield(finished.terminationStatus)
            completion.finish()
        }
        try process.run()
        let limit = 32 * 1024 * 1024
        // Both pipes must drain while the process runs. Blocking reads stay off the UI thread.
        async let errorBytes = Self.diagnostics(errors, input: input, confirmTransfer: confirmTransfer, progress: progress)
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
    func read<T: Decodable & Sendable>(_ args: [String], confirmTransfer: TransferDecision? = nil, progress: Progress? = nil) async throws -> T {
        try JSONDecoder().decode(T.self, from: await run(args, confirmTransfer: confirmTransfer, progress: progress))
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
