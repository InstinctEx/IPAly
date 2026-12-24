import SwiftUI
import UniformTypeIdentifiers

enum Policy: String, CaseIterable {
    case main = "Main only", separate = "Separate profiles", strip = "Remove selected"
    var mode: String { self == .separate ? "separate-profiles" : "main-only" }
}

enum SigningAction: Equatable {
    case install, macInstall, export
}

@MainActor
final class Workbench: ObservableObject {
    @Published var account: AccountEvent?
    @Published private(set) var accountLocked = false
    @Published var registration: ProvisionRequest?
    @Published var teamID = "" { didSet { if teamID != oldValue && useAccount { invalidateProfiles() } } }
    @Published var useAccount = true { didSet { if useAccount != oldValue { invalidateProfiles() } } }
    @Published var managed = false
    @Published var renew = false
    @Published var file: URL? { didSet { invalidateProfiles() } }
    @Published var inventory: Inspection?
    @Published var policy = Policy.main { didSet { if policy != oldValue && useAccount { invalidateProfiles() } } }
    @Published var deviceID = "" { didSet { if deviceID != oldValue && useAccount && !useMac { invalidateProfiles() } } }
    @Published var devices = [Device]()
    @Published var useMac = false {
        didSet {
            if useMac != oldValue { invalidateProfiles(); remember = false; wifiRefresh = false }
        }
    }
    var macAvailable: Bool {
        #if arch(arm64)
        true
        #else
        false
        #endif
    }
    var destinationLabel: String { useMac ? "This Apple silicon Mac" : (device?.label ?? "Disconnected") }
    @Published var identity = ""
    @Published var identities = [String]()
    @Published var profiles = [URL]()
    @Published var libraries = [URL]() { didSet { if libraries != oldValue && useAccount { invalidateProfiles() } } }
    @Published var scheduled: Bool?
    @Published var wifiRefresh = false
    @Published var removed = Set<String>() { didSet { if removed != oldValue && useAccount { invalidateProfiles() } } }
    @Published var remember = false
    @Published var recipes = [Recipe]()
    @Published var openAfterInstall = true
    @Published var activity = ""
    @Published var message = ""
    @Published private(set) var exportedIPA: URL?
    @Published private(set) var installedApp: URL?
    @Published var problem = ""
    @Published var canCancel = false
    private let cli: Bridge
    private var preparedInputDigest: String?
    private let launch: (URL) -> Bool
    init(cli: Bridge = Bridge(), launch: @escaping (URL) -> Bool = { NSWorkspace.shared.open($0) }) {
        self.cli = cli
        self.launch = launch
    }
    private var cancelled = false
    var busy: Bool { !activity.isEmpty }
    var device: Device? { devices.first { $0.id == deviceID } }
    var configured: Bool {
        inventory != nil && !identity.isEmpty && !profiles.isEmpty && (!useAccount || managed)
    }

    private func invalidateProfiles() {
        if managed { identity = "" }
        managed = false
        preparedInputDigest = nil
        renew = false
        profiles = []
        registration = nil
    }

    var requiresExtensionDecision: Bool {
        guard useAccount, policy != .separate, let inventory else { return false }
        return inventory.inventory.extensions.contains { !removed.contains($0.path) }
    }

    var readyForRegistration: Bool {
        guard useAccount, let inventory else { return false }
        return account?.event == "ready" && account?.expired != true && !requiresExtensionDecision && !teamID.isEmpty && (useMac ? macAvailable : device != nil) && inventory.plan.new_registrations_max != nil
    }

    var needsSignIn: Bool { useAccount && (account == nil || account?.expired == true) }
    var primaryAction: SigningAction { useMac ? .macInstall : (!useAccount && device == nil ? .export : .install) }
    var actionHint: String {
        if inventory == nil { return "Choose an IPA to get started." }
        if configured || readyForRegistration {
            if primaryAction == .export { return "Ready to export a signed IPA." }
            return useMac ? "Existing apps won’t be replaced." : "Sideloading can update an existing app with this bundle ID."
        }
        if !useAccount { return "Select a signing identity and add the provisioning profiles." }
        if needsSignIn { return accountLocked ? "Unlock the saved session to use this account." : "Sign in to sideload this app." }
        if !useMac && device == nil { return "Connect and select an iPhone to prepare its profiles." }
        if teamID.isEmpty { return "Choose a development team." }
        if requiresExtensionDecision { return "Choose Separate profiles or remove the app extensions." }
        return "Check the app and extension bundle IDs."
    }

    func start(_ action: SigningAction) {
        guard registration == nil, let inventory, action == primaryAction || action == .export else { return }
        if action == .macInstall {
            let name = (inventory.inventory.app.path as NSString).lastPathComponent
            let target = URL(fileURLWithPath: "/Applications/iOS").appendingPathComponent(name)
            if FileManager.default.fileExists(atPath: target.path) {
                problem = "An app named \(name) already exists in /Applications/iOS. It was left unchanged."
                return
            }
        }
        if configured {
            perform("Checking profiles and application…", cancellable: true) { [self] in
                try await checkSigning(action)
            }
        } else if useAccount && readyForRegistration {
            resolveAccount(action)
        }
    }

    func unlockAccount() {
        perform("Unlocking saved account…") { [self] in
            setAccount(try await cli.read(["account", "status"]))
        }
    }

    func setAccount(_ event: AccountEvent, newLogin: Bool = false) {
        if (newLogin || event.expired == true || event.email != account?.email || event.event != "ready") && useAccount { invalidateProfiles() }
        accountLocked = event.event == "locked"
        account = event.event == "ready" ? event : nil
        let teams = account?.teams ?? []
        if !teams.contains(where: { $0.id == teamID }) {
            teamID = teams.count == 1 ? teams[0].id : ""
        }
    }

    func logout() {
        perform("Signing out…") { [self] in
            try await cli.run(["account", "logout"])
            account = nil
            teamID = ""
            invalidateProfiles()
            message = "Signed out on this Mac."
        }
    }

    private var registrationArgs: [String] {
        guard let file else { return [] }
        var args = [file.path, "--team", teamID, "--mode", policy.mode]
        args += useMac ? ["--mac"] : ["--device", deviceID]
        if policy == .strip { args += removed.sorted().flatMap { ["--remove-extension", $0] } }
        args += libraries.flatMap { ["--library", $0.path] }
        return args
    }

    private func resolveAccount(_ action: SigningAction) {
        guard readyForRegistration else { return }
        let args = registrationArgs
        perform("Checking existing registrations…", cancellable: true) { [self] in
            let plan: AccountPlan = try await cli.read(["account", "resolve"] + args)
            guard plan.ids.first == inventory?.inventory.app.info.bundle_id,
                  Set(plan.ids) == Set(inventory?.plan.ids_requested ?? []) else {
                throw Failure("App IDs changed. Reopen this IPA and inspect the new signing plan.")
            }
            guard !cancelled, registrationArgs == args else { return }
            if plan.changesAccount {
                registration = ProvisionRequest(plan: plan, arguments: args, teamID: teamID, action: action)
            } else if let result = plan.credentials {
                try await useProfiles(result, for: action)
            } else {
                throw Failure("No matching profiles returned. Check the selected team.")
            }
        }
    }

    func approve(_ request: ProvisionRequest) {
        guard !busy, registration?.id == request.id, request.arguments == registrationArgs,
              !request.plan.insufficientCapacity else { return }
        registration = nil
        perform("Applying approved Apple Account changes…") { [self] in
            let result: Credentials = try await cli.read(["account", "prepare"] + request.arguments + ["--confirm", request.plan.digest])
            guard request.arguments == registrationArgs else { return }
            try await useProfiles(result, for: request.action)
        }
    }

    private func useProfiles(_ result: Credentials, for action: SigningAction) async throws {
        preparedInputDigest = result.input_digest
        identity = result.identity
        if !identities.contains(identity) { identities.append(identity) }
        profiles = result.profiles.map { URL(fileURLWithPath: $0) }
        managed = true
        activity = "Checking profiles and application…"
        try await checkSigning(action)
    }

    func perform(_ text: String, cancellable: Bool = false,
                 _ operation: @escaping @MainActor () async throws -> Void) {
        guard !busy else { return }
        activity = text
        message = ""
        exportedIPA = nil
        installedApp = nil
        problem = ""
        canCancel = cancellable
        cancelled = false
        Task {
            defer { activity = ""; canCancel = false }
            do { try await operation() }
            catch { if !cancelled { problem = error.localizedDescription } }
            if cancelled { registration = nil; message = "Cancelled." }
        }
    }

    func cancel() {
        cancelled = true
        canCancel = false
        activity = "Finishing the current check…"
    }

    func scan(initial: Bool = false) {
        perform("Checking USB and Keychain…") { [self] in
            var failures = [String]()
            do {
                devices = try await cli.read(["devices"])
                if initial && devices.isEmpty && macAvailable { useMac = true }
            } catch {
                if initial && macAvailable { useMac = true }
                devices = []
                failures.append(error.localizedDescription)
            }
            if device == nil { deviceID = devices.count == 1 ? devices[0].id : "" }
            do {
                identities = try await cli.read(["identities"])
                if !identities.contains(identity) { if managed { invalidateProfiles() }; identity = identities.count == 1 ? identities[0] : "" }
            } catch {
                identities = []
                if managed { invalidateProfiles() }
                identity = ""
                failures.append(error.localizedDescription)
            }
            do { recipes = try await cli.read(["refresh-list"]) }
            catch { recipes = []; failures.append(error.localizedDescription) }
            do {
                let status: Schedule = try await cli.read(["schedule", "status"])
                scheduled = status.enabled
            } catch { scheduled = nil; failures.append(error.localizedDescription) }
            if account == nil && !accountLocked {
                do { setAccount(try await cli.read(["account", "status", "--quiet"])) }
                catch { account = nil; if useAccount { invalidateProfiles() }; failures.append(error.localizedDescription) }
            }
            problem = failures.joined(separator: "\n")
        }
    }

    func schedule(_ enabled: Bool) {
        perform("Updating background checks…") { [self] in
            try await cli.run(["schedule", enabled ? "enable" : "disable"])
            let status: Schedule = try await cli.read(["schedule", "status"])
            scheduled = status.enabled
            message = status.enabled ? "Background checks enabled." : "Background checks disabled."
        }
    }

    func pair() {
        perform("Unlock your iPhone and accept Trust…") { [self] in
            try await cli.run(["pair", deviceID])
            message = "Paired. Scan again to update device details."
        }
    }

    func choose(_ ext: String, multiple: Bool = false, title: String) -> [URL] {
        let picker = NSOpenPanel()
        picker.allowsMultipleSelection = multiple
        picker.title = title
        picker.allowedContentTypes = [UTType(filenameExtension: ext) ?? .data]
        return picker.runModal() == .OK ? picker.urls : []
    }

    func open(_ url: URL) {
        guard !busy, registration == nil else { return }
        guard url.isFileURL, url.pathExtension.lowercased() == "ipa" else {
            problem = "Choose one local .ipa file."
            return
        }
        file = url
        libraries = []
        removed = []
        profiles = []
        policy = .main
        remember = false
        wifiRefresh = false
        inspect()
    }

    func inspect() {
        guard let file else { return }
        inventory = nil
        perform("Inspecting IPA…", cancellable: true) { [self] in
            let result: Inspection = try await cli.read(["plan", file.path, "--mode", policy.mode, "--json"])
            if !cancelled {
                inventory = result
                removed = policy == .strip ? Set(result.inventory.extensions.map(\.path)) : []
            }
        }
    }

    private func checkSigning(_ action: SigningAction) async throws {
        guard let file, configured, action == .export || action == primaryAction else { return }
        var args = [file.path, "--identity", identity, "--mode", policy.mode]
        if useMac {
            args.append("--mac")
        } else if action == .install {
            guard device != nil else { throw Failure("Connect and select an iPhone before installing.") }
            args += ["--device", deviceID]
            if remember && wifiRefresh { args.append("--wifi-refresh") }
            if remember && managed && renew { args.append("--auto-renew") }
        }
        args += profiles.flatMap { ["--profile", $0.path] }
        args += libraries.flatMap { ["--library", $0.path] }
        if policy == .strip { args += removed.sorted().flatMap { ["--remove-extension", $0] } }
        let summary: Review = try await cli.read(["preflight"] + args)
        if managed && summary.input_digest != preparedInputDigest {
            invalidateProfiles()
            throw Failure("The IPA or libraries changed since account preparation. Review registrations again.")
        }
        guard !cancelled else { return }
        guard summary.bundle_id == inventory?.inventory.app.info.bundle_id,
              !managed || summary.team == teamID else {
            throw Failure("The app or signing team changed. Reopen this IPA.")
        }
        canCancel = false
        let exporting = action == .export
        var command = [exporting ? "export" : "install"] + args + ["--confirm", summary.digest]
        var destination: URL?
        if exporting {
            let panel = NSSavePanel()
            panel.nameFieldStringValue = file.deletingPathExtension().lastPathComponent + "-signed.ipa"
            if let type = UTType(filenameExtension: "ipa") { panel.allowedContentTypes = [type] }
            guard panel.runModal() == .OK, let url = panel.url else { return }
            guard !FileManager.default.fileExists(atPath: url.path) else {
                throw Failure("Choose a new filename. Existing files are protected.")
            }
            destination = url
            command += ["--output", url.path]
        } else if action == .install && remember {
            command += ["--remember"]
        }
        activity = exporting ? "Signing and exporting…" : "Signing and installing on \(destinationLabel)…"
        let receipt: Receipt = try await cli.read(command)
        message = (exporting ? "Exported. " : "Installed. ") + receipt.summary
        problem = receipt.warning ?? ""
        if let destination { exportedIPA = destination }
        else if action == .macInstall, let path = receipt.installed_app {
            let url = URL(fileURLWithPath: path)
            installedApp = url
            if openAfterInstall && !launch(url) {
                problem = "Installed, but macOS couldn’t open the app. Check its profile and compatibility."
            }
        } else if action == .install && remember { recipes = try await cli.read(["refresh-list"]) }
    }

    func manage(_ item: Recipe, forget: Bool, renew: [URL] = []) {
        perform(forget ? "Removing refresh data…" : "Refreshing on the paired device…") { [self] in
            if forget {
                try await cli.run(["forget", item.key])
                message = "Refresh data removed."
            } else {
                let receipt: Receipt = try await cli.read(["refresh", item.key] + renew.flatMap { ["--profile", $0.path] })
                message = "Refreshed. " + receipt.summary
                problem = receipt.warning ?? ""
            }
            recipes = try await cli.read(["refresh-list"])
        }
    }
}

