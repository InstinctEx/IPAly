import Foundation
import Combine

struct Team: Decodable, Identifiable {
    let id, name: String
}
struct TrustedNumber: Decodable, Identifiable { let id, suffix: String }
struct AccountEvent: Decodable {
    let event: String
    let message: String?
    let email: String?
    let provider: String?
    let teams: [Team]?
    let sms, unknown, retry, expired, provider_changed: Bool?
    let numbers: [TrustedNumber]?
}
struct AppGroupReview: Decodable {
    let identifier: String
    let create: Bool
    let enable, assign: [String]
}
struct SigningOverrides: Decodable {
    let suffix, display_name: String?
    let debug: Bool
}
struct CertificateList: Decodable {
    struct Entry: Decodable {
        let name, machine_name, serial, status, digest: String?
        let expires: TimeInterval?
        let has_local_key: Bool?
        let saved_apps: Int?
        var keyStatus: String {
            has_local_key.map { $0 ? "Signing identity on this Mac" : "No matching valid identity" } ?? "Local identity unknown"
        }
    }
    let team: String
    let certificates: [Entry]
}
struct AppIDList: Decodable {
    struct Entry: Decodable {
        let identifier: String
        let name: String?
        let expires: TimeInterval?
    }
    let team: String
    let apps: [Entry]
    let available, maximum: Int?
}
struct AccountPlan: Decodable {
    let ids, new_ids, source_ids: [String]
    let personal: Bool
    let register_device, create_certificate: Bool
    let installed_build, selected_build: String?
    let inspected, retained: [String]
    let other_copy, storage_warning: Bool
    let library_actions: [String]
    let digest: String
    let available: Int?
    let credentials: Credentials?
    let app_group: AppGroupReview?
    let customization: SigningOverrides?
    var requiresReview: Bool {
        customization?.suffix != nil || customization?.display_name != nil || customization?.debug == true
    }
    var changesAccount: Bool { register_device || create_certificate || !new_ids.isEmpty || app_group != nil }
    var insufficientCapacity: Bool { available.map { $0 >= 0 && $0 < new_ids.count } ?? false }
}
struct Credentials: Decodable {
    let identity, bundle_id: String
    let personal: Bool
    let input_digest: String
    let profiles: [String]
}
struct ProvisionRequest: Identifiable {
    let id = UUID()
    let plan: AccountPlan
    let arguments: [String]
    let teamID: String
    let action: SigningAction
    let refreshChoice: String
}

// One helper owns the protocol from credential submission through the optional
// trusted-device challenge. Its stdout is parsed as events, never displayed raw.
@MainActor
final class AccountLogin: ObservableObject {
    @Published var challenged = false
    @Published var sms = false
    @Published var unknown = false
    @Published var numbers: [TrustedNumber] = []
    @Published var waiting = false
    @Published var problem = ""
    @Published var authenticationNotice = ""
    private let executable: URL
    private let timeout: Duration
    private var deadline: Task<Void, Never>?
    private var child: Process?
    private var input: Pipe?
    private var output: Pipe?
    private let failure = Failure("Sign-in failed. Check your account, verification code and network connection, then try again.")

    init(executable: URL = Bridge().executable, timeout: Duration = .seconds(605)) {
        self.executable = executable
        self.timeout = timeout
    }

    func stop() {
        deadline?.cancel()
        deadline = nil
        try? input?.fileHandleForWriting.close()
        if let child, child.isRunning { child.terminate() }
        child = nil
        input = nil
        output = nil
        waiting = false
        challenged = false
        unknown = false
        numbers = []
    }

    private static func next(_ handle: FileHandle) async throws -> AccountEvent {
        try await withCheckedThrowingContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                continuation.resume(with: Result {
                    var bytes = Data()
                    while bytes.count < 65536, let byte = try handle.read(upToCount: 1)?.first {
                        if byte == 10 { return try JSONDecoder().decode(AccountEvent.self, from: bytes) }
                        bytes.append(byte)
                    }
                    throw Failure("No sign-in response.")
                })
            }
        }
    }

    // This operation uses an explicitly reserved synthetic address in the
    // helper. It never accepts a password or sends a verification request.
    func checkAuthentication(reset: Bool, provider: String = "local") {
        guard !waiting, child == nil, !challenged else { return }
        problem = ""
        authenticationNotice = ""
        let process = Process(), reader = Pipe()
        process.executableURL = executable
        process.arguments = ["account", "diagnose", "--local"] + (reset ? ["--reset"] : []) + (provider == "local" ? [] : ["--provider", provider])
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = reader
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
            child = process
            output = reader
            waiting = true
            deadline = Task {
                do { try await Task.sleep(for: timeout) }
                catch { return }
                guard self.child === process else { return }
                stop()
                problem = "Authentication check timed out. Try again later."
            }
            Task {
                do {
                    let event = try await Self.next(reader.fileHandleForReading)
                    guard self.child === process else { return }
                    stop()
                    if event.event == "diagnostic" {
                        authenticationNotice = "Apple responded to the test request. Sign in to verify your account."
                    } else {
                        problem = event.message ?? "Authentication check failed."
                    }
                } catch {
                    guard self.child === process else { return }
                    stop()
                    problem = "Authentication check failed. Check Keychain access and try again."
                }
            }
        } catch {
            stop()
            problem = "Authentication helper could not start."
        }
    }

    func submit(_ values: [String: String], provider: String = "local", ready: @escaping (AccountEvent) -> Void) {
        guard !waiting else { return }
        authenticationNotice = ""
        problem = ""
        deadline?.cancel()
        deadline = nil
        do {
            if child == nil {
                let process = Process(), writer = Pipe(), reader = Pipe()
                process.executableURL = executable
                process.arguments = ["account", "login"] + (provider == "local" ? [] : ["--provider", provider])
                process.standardInput = writer
                process.standardOutput = reader
                process.standardError = FileHandle.nullDevice
                try process.run()
                child = process
                input = writer
                output = reader
            }
            guard let child, let input, let output, child.isRunning else { throw failure }
            var data = try JSONEncoder().encode(values)
            defer { data.resetBytes(in: data.indices) }
            data.append(10)
            guard data.count <= 4096 else { throw failure }
            try input.fileHandleForWriting.write(contentsOf: data)
            waiting = true
            deadline = Task {
                do { try await Task.sleep(for: timeout) }
                catch { return }
                guard self.child === child else { return }
                stop()
                problem = "Sign-in timed out. Check your connection and try again."
            }
            Task {
                do {
                    let event = try await Self.next(output.fileHandleForReading)
                    guard self.child === child else { return }
                    deadline?.cancel()
                    deadline = nil
                    waiting = false
                    switch event.event {
                    case "code":
                        sms = event.sms == true
                        unknown = event.unknown == true
                        numbers = event.numbers ?? []
                        challenged = true
                        if event.retry == true { problem = "Apple could not verify the previous attempt. Try again or choose another method." }
                        deadline = Task {
                            do { try await Task.sleep(for: .seconds(120)) }
                            catch { return }
                            guard self.child === child else { return }
                            stop()
                            problem = "Verification expired. Sign in again."
                        }
                    case "failed":
                        stop()
                        problem = event.message ?? failure.localizedDescription
                    case "ready":
                        self.child = nil
                        stop()
                        ready(event)
                    default: throw failure
                    }
                } catch {
                    guard self.child === child else { return }
                    stop()
                    problem = failure.localizedDescription
                }
            }
        } catch {
            stop()
            problem = failure.localizedDescription
        }
    }
}
