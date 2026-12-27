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
    @Published var teamID = "" { didSet { if teamID != oldValue && useAccount { invalidateProfiles(); if renew { renewalNeedsReview = true } } } }
    @Published var useAccount = true { didSet { if useAccount != oldValue { invalidateProfiles(); resetOverrides(); renew = false } } }
    @Published var managed = false
    @Published var renew = false {
        didSet { renewalNeedsReview = renew && (needsSignIn || teamID.isEmpty) }
    }
    private(set) var renewalNeedsReview = false
    var confirmRenewal: (String, String) -> Bool? = { email, team in
        let alert = NSAlert()
        alert.messageText = "Renew profiles with Apple?"
        alert.informativeText = "Confirm renewal for \(email) on team \(team). Local renewal instead requires newer matching profiles on this Mac. Scheduling is a separate choice."
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Renew with Apple")
        alert.addButton(withTitle: "Use local profiles")
        switch alert.runModal() {
        case .alertSecondButtonReturn: return true
        case .alertThirdButtonReturn: return false
        default: return nil
        }
    }
    var refreshChoice: String {
        guard remember else { return "Don’t save inputs" }
        return (useAccount && renew ? "Apple renewal" : "Local profiles") + (wifiRefresh ? " · USB or paired Wi-Fi" : " · USB only")
    }
    @Published var file: URL? { didSet { invalidateProfiles(); renew = false; resetOverrides() } }
    @Published var inventory: Inspection?
    @Published var policy = Policy.main { didSet { if policy != oldValue && useAccount { invalidateProfiles() } } }
    @Published var deviceID = "" { didSet { if deviceID != oldValue && useAccount && !useMac { invalidateProfiles() } } }
    @Published var devices = [Device]()
    @Published var useMac = false {
        didSet {
            if useMac != oldValue { invalidateProfiles(); remember = false; wifiRefresh = false; renew = false; matchInstalled = false }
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
    @Published private(set) var libraries = [URL]()
    private var libraryDigests = [String]()
    private var inspected: [String] {
        guard let digest = inventory?.ipa_digest else { return [] }
        return [digest] + libraryDigests
    }
    func changeLibraries(_ selection: [URL]) {
        perform("Checking libraries…") { [self] in
            let hashes: [String] = selection.isEmpty ? [] : try await cli.read(["library-digests"] + selection.map(\.path))
            guard hashes.count == selection.count else { throw Failure("Check the selected libraries.") }
            for (index, url) in selection.enumerated() {
                if let old = libraries.firstIndex(of: url), hashes[index] != libraryDigests[old] {
                    throw Failure("A library changed. Remove it and select it again.")
                }
            }
            if useAccount { invalidateProfiles() }
            libraryDigests = hashes
            libraries = selection
        }
    }
    private var libraryArgs: [String] { libraries.flatMap { ["--library", $0.path] } }
    @Published var scheduled: Bool?
    @Published var wifiRefresh = false
    @Published var removed = Set<String>() { didSet { if removed != oldValue && useAccount { invalidateProfiles() } } }
    @Published var remember = false
    @Published private(set) var recipes = [Recipe]()
    @Published private(set) var recipeProblem = ""
    @Published private(set) var loadingRecipes = false
    @Published private(set) var unreadableRecipes = 0
    private var listGeneration = 0
    func reloadRecipes() async {
        listGeneration &+= 1
        let generation = listGeneration
        loadingRecipes = true
        defer { if generation == listGeneration { loadingRecipes = false } }
        do {
            let listing: RecipeListing = try await cli.read(["refresh-list", "--report"])
            guard generation == listGeneration else { return }
            recipes = listing.items
            unreadableRecipes = listing.unreadable
            recipeProblem = ""
        } catch {
            guard generation == listGeneration else { return }
            recipes = []
            unreadableRecipes = 0
            recipeProblem = "Couldn’t load saved apps. " + error.localizedDescription
        }
    }
    @Published var openAfterInstall = true
    @Published var matchInstalled = false { didSet { if matchInstalled != oldValue { invalidateProfiles() } } }
    @Published var adapt = true { didSet { if adapt != oldValue && useAccount { invalidateProfiles(); resetOverrides() } } }
    @Published var provisionGroups = false { didSet { if provisionGroups != oldValue { invalidateProfiles() } } }
    @Published var bundleSuffix = "" { didSet { if bundleSuffix != oldValue { invalidateProfiles() } } }
    @Published var customName = "" { didSet { if customName != oldValue { invalidateProfiles() } } }
    @Published var allowDebugging = false { didSet { if allowDebugging != oldValue { invalidateProfiles() } } }
    private func resetOverrides() {
        bundleSuffix = ""
        customName = ""
        allowDebugging = false
        provisionGroups = false
        matchInstalled = false
    }
    var selectedSuffix: String {
        guard useAccount && adapt && !matchInstalled else { return "" }
        return bundleSuffix.trimmingCharacters(in: .whitespacesAndNewlines)
    }
    private var overrideArgs: [String] {
        guard useAccount && adapt else { return [] }
        let name = customName.trimmingCharacters(in: .whitespacesAndNewlines)
        var args: [String] = []
        if !selectedSuffix.isEmpty { args += ["--bundle-suffix", selectedSuffix] }
        if !name.isEmpty { args += ["--display-name", name] }
        if allowDebugging { args.append("--allow-debugging") }
        return args
    }
    var targetIDs: [String] {
        guard let base = expectedIDs.first, !selectedSuffix.isEmpty else { return expectedIDs }
        return expectedIDs.map { base + "." + selectedSuffix + $0.dropFirst(base.count) }
    }
    @Published var requestLogin = false
    @Published var usbIssue = ""
    var destinationChosen = false
    private var preparedBundleID: String?
    private var personalCopy = false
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

    func invalidateProfiles() {
        if managed { identity = "" }
        managed = false
        preparedInputDigest = nil
        preparedBundleID = nil
        personalCopy = false
        profiles = []
        registration = nil
    }

    var extensions: [Inspection.Component] { inventory?.inventory.extensions ?? [] }
    var kept: [Inspection.Component] { extensions.filter { !removed.contains($0.path) } }
    var expectedIDs: [String] { inventory?.plan.ids_requested ?? [] }

    func chooseExtensions(removing selection: Set<String>, separate: Bool = false) {
        guard let file, let inventory else { return }
        let next: Policy = selection.count == extensions.count ? .strip : (separate ? .separate : .main)
        perform("Checking extension selection…") { [self] in
            let args = ["plan", file.path, "--mode", next.mode, "--json", "--snapshot"] + selection.sorted().flatMap { ["--remove-extension", $0] }
            let updated: Inspection = try await cli.read(args)
            guard updated.ipa_digest == inventory.ipa_digest else {
                self.inventory = nil
                throw Failure("The IPA changed. Open it again.")
            }
            removed = selection
            policy = next
            self.inventory = updated
        }
    }

    var sharesProfile: Bool { useAccount && adapt && policy == .main && !kept.isEmpty }

    var requiresExtensionDecision: Bool {
        guard useAccount, !adapt, policy != .separate, let inventory else { return false }
        return inventory.inventory.extensions.contains { !removed.contains($0.path) }
    }

    var selectionValid: Bool {
        guard let plan = inventory?.plan else { return false }
        return plan.blockers.isEmpty && plan.new_registrations_max != nil && plan.retained == kept.map(\.path)
    }

    var readyForRegistration: Bool {
        guard selectionValid, useAccount else { return false }
        return account?.event == "ready" && account?.expired != true && !requiresExtensionDecision && !teamID.isEmpty && (useMac ? macAvailable : device != nil)
    }

    var providerChanged: Bool { useAccount && account?.provider_changed == true }
    var needsSignIn: Bool { useAccount && (account == nil || account?.expired == true) }
    var exportBlocked: Bool { matchInstalled && useAccount && adapt && !useMac }
    private var exportDestination: URL?
    var chooseExport: (URL, String) -> URL? = { file, identifier in
        let panel = NSSavePanel()
        panel.message = "Export bundle ID \(identifier). Any account changes require separate approval."
        panel.nameFieldStringValue = file.deletingPathExtension().lastPathComponent + "-signed.ipa"
        if let type = UTType(filenameExtension: "ipa") { panel.allowedContentTypes = [type] }
        return panel.runModal() == .OK ? panel.url : nil
    }
    var confirmPermissions: ([PermissionReview]) -> Bool = { reports in
        let alert = NSAlert()
        alert.messageText = "Review permission changes"
        alert.informativeText = "These changes apply to the signed copy. A retained permission still needs testing on the device. Cancel stops signing. Previously approved Apple Account changes remain."
        let details = NSHostingView(rootView: ScrollView {
            Text(reports.map(\.summary).joined(separator: "\n\n"))
                .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
        }.frame(width: 380, height: 190))
        details.frame.size = details.fittingSize
        alert.accessoryView = details
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Continue signing")
        return alert.runModal() == .alertSecondButtonReturn
    }

    var confirmLocalUpdate: (String) -> Bool = { details in
        let alert = NSAlert()
        alert.messageText = "Update the installed app?"
        alert.informativeText = details
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Update")
        return alert.runModal() == .alertSecondButtonReturn
    }

    var primaryAction: SigningAction { useMac ? .macInstall : (!useAccount && device == nil ? .export : .install) }
    var actionHint: String {
        if inventory == nil { return "" }
        if !selectionValid { return "Check App details for unsupported components or invalid IDs." }
        if !useMac && device == nil && useAccount { return usbIssue.isEmpty ? "Connect and unlock your iPhone." : usbIssue }
        if requiresExtensionDecision { return "Choose separate profiles or remove extensions." }
        if providerChanged { return "Provider setup changed. Sign out in Settings and review the provider." }
        if needsSignIn { return accountLocked ? "Start will unlock your saved account." : "Sign in when prompted to continue." }
        if useAccount && teamID.isEmpty { return "Choose a development team." }
        if !useAccount && !configured { return "Choose an identity and profiles in Settings." }
        if !configured && !readyForRegistration { return "Check the app and extension IDs." }
        if primaryAction == .export { return "Choose where to save your signed IPA." }
        if matchInstalled && useAccount && adapt && !useMac { return "Update only. Turn off Match installed team suffix to export." }
        if !selectedSuffix.isEmpty { return "Separate copy · " + (targetIDs.first ?? selectedSuffix) }
        if sharesProfile { return "One App ID. Some extensions may not work." }
        return useMac ? "You’ll confirm before replacing a matching Mac app." : "You’ll review any matching app before updating."
    }

    var canStart: Bool {
        guard selectionValid, !providerChanged, !requiresExtensionDecision else { return false }
        if !useAccount { return configured }
        return (useMac || device != nil) && (needsSignIn || readyForRegistration || configured)
    }

    func begin() {
        guard canStart, !busy else { return }
        if useAccount && accountLocked {
            perform("Unlocking account…") { [self] in
                setAccount(try await cli.read(["account", "status"]))
                if providerChanged { return }
                if needsSignIn { requestLogin = true }
                else if readyForRegistration { try await proceed(primaryAction) }
            }
        } else if needsSignIn { requestLogin = true }
        else { start(primaryAction) }
    }

    func start(_ action: SigningAction) {
        guard registration == nil, selectionValid, action == primaryAction || action == .export else { return }
        guard configured || readyForRegistration else { return }
        perform("Checking app…", cancellable: true) { [self] in
            try await proceed(action)
        }
    }

    private func proceed(_ action: SigningAction) async throws {
        guard !inspected.isEmpty else { throw Failure("Inspect the IPA again.") }
        if action == .export {
            exportDestination = nil
            guard !exportBlocked else { throw Failure("Turn off Match installed team suffix to export the original ID.") }
            guard let file, let id = targetIDs.first, let url = chooseExport(file, id) else {
                message = "Cancelled."
                return
            }
            guard !FileManager.default.fileExists(atPath: url.path) else {
                throw Failure("Choose a new filename. Existing files are protected.")
            }
            exportDestination = url
        }
        if action == .install && useAccount && remember && renew && renewalNeedsReview {
            guard let email = account?.email, !teamID.isEmpty, let confirmed = confirmRenewal(email, teamID) else {
                message = "Cancelled."
                return
            }
            renew = confirmed
        }
        if action == .install {
            guard let phone = device else { throw Failure("Reconnect your iPhone.") }
            activity = "Checking connection. Tap Trust on your iPhone if asked."
            try await cli.run(["pair", phone.id])
            guard !cancelled, deviceID == phone.id else { return }
        }
        if action == .install && useAccount {
            try await resolveAccount(action)
        } else if configured { try await checkSigning(action) }
        else if useAccount { try await resolveAccount(action) }
    }

    func unlockAccount() {
        perform("Unlocking saved account…") { [self] in
            setAccount(try await cli.read(["account", "status"]))
        }
    }

    func setAccount(_ event: AccountEvent, newLogin: Bool = false) {
        if (newLogin || event.expired == true || event.email != account?.email || event.event != "ready") && useAccount {
            invalidateProfiles()
            if renew { renewalNeedsReview = true }
        }
        accountLocked = event.event == "locked"
        account = event.event == "ready" ? event : nil
        let teams = account?.teams ?? []
        if !teams.contains(where: { $0.id == teamID }) {
            teamID = teams.count == 1 ? teams[0].id : ""
        }
    }

    func logout() {
        perform("Signing out…") { [self] in
            do {
                try await cli.run(["account", "logout"])
            } catch {
                invalidateProfiles()
                if let status: AccountEvent = try? await cli.read(["account", "status", "--quiet"]) {
                    setAccount(status)
                } else {
                    account = nil
                    accountLocked = true
                }
                throw error
            }
            account = nil
            accountLocked = false
            if renew { renewalNeedsReview = true }
            teamID = ""
            invalidateProfiles()
            message = "Signed out on this Mac."
        }
    }

    private func registrationArgs(_ action: SigningAction) -> [String] {
        guard let file else { return [] }
        var args = [file.path, "--team", teamID, "--mode", policy.mode]
        args += inspected.flatMap { ["--inspected", $0] }
        if adapt { args.append("--adapt") }
        if useAccount && adapt && provisionGroups { args.append("--provision-groups") }
        args += overrideArgs
        if action == .install {
            args.append("--for-install")
            if matchInstalled && adapt { args.append("--match-installed") }
        }
        args += useMac ? ["--mac"] : ["--device", deviceID]
        args += removed.sorted().flatMap { ["--remove-extension", $0] }
        args += libraryArgs
        return args
    }

    private func resolveAccount(_ action: SigningAction) async throws {
        guard readyForRegistration else { return }
        let args = registrationArgs(action)
        activity = "Checking signing options…"
        let plan: AccountPlan = try await cli.read(["account", "resolve"] + args)
        let matching = args.contains("--match-installed")
        guard plan.inspected == inspected, plan.selected_build == inventory?.inventory.app.info.build,
              plan.retained == kept.map(\.path) else { throw Failure("Selected inputs changed. Open the IPA again.") }
        guard matching ? (plan.installed_build != nil && plan.personal) : plan.ids == targetIDs,
              plan.source_ids == expectedIDs, plan.ids.count == expectedIDs.count,
              (!sharesProfile || plan.personal), plan.personal ? adapt : plan.ids == targetIDs else {
            throw Failure("App IDs changed. Open the IPA again.")
        }
        guard !cancelled, registrationArgs(action) == args else { return }
        if plan.requiresReview || plan.other_copy || plan.changesAccount || plan.installed_build != nil {
            registration = ProvisionRequest(plan: plan, arguments: args, teamID: teamID, action: action, refreshChoice: refreshChoice)
        } else if let result = plan.credentials {
            try await useProfiles(result, plan: plan, for: action)
        } else {
            throw Failure("No matching profiles returned. Check the selected team.")
        }
    }

    func approve(_ request: ProvisionRequest, allowLoginReset: Bool = false) {
        guard !busy, registration?.id == request.id, request.arguments == registrationArgs(request.action),
              request.refreshChoice == refreshChoice, !request.plan.insufficientCapacity else { return }
        registration = nil
        perform(request.plan.changesAccount ? "Applying approved Apple Account changes…" : "Checking the update…") { [self] in
            let result: Credentials = try await cli.read(["account", "prepare"] + request.arguments + ["--confirm", request.plan.digest])
            guard request.arguments == registrationArgs(request.action) else { return }
            try await useProfiles(result, plan: request.plan, for: request.action, allowLoginReset: allowLoginReset && request.plan.storage_warning)
        }
    }

    private func useProfiles(_ result: Credentials, plan: AccountPlan, for action: SigningAction, allowLoginReset: Bool = false) async throws {
        guard result.personal == plan.personal, result.bundle_id == plan.ids.first else {
            throw Failure("The approved app identity changed. Try again.")
        }
        personalCopy = result.personal
        preparedBundleID = result.bundle_id
        preparedInputDigest = result.input_digest
        identity = result.identity
        if !identities.contains(identity) { identities.append(identity) }
        profiles = result.profiles.map { URL(fileURLWithPath: $0) }
        managed = true
        activity = "Checking profiles and application…"
        try await checkSigning(action, updateFrom: plan.installed_build, allowLoginReset: allowLoginReset)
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

    private func readyForTransfer() -> Bool {
        canCancel = false
        return !cancelled
    }

    func cancel() {
        cancelled = true
        canCancel = false
        activity = "Finishing the current check…"
    }

    private var scanningAtLaunch = false
    private var queuedIPA: URL?
    var canOpen: Bool { (!busy || scanningAtLaunch) && registration == nil }

    func scan(initial: Bool = false) {
        guard !busy else { return }
        scanningAtLaunch = initial
        perform("Checking USB and Keychain…") { [self] in
            var failures = [String]()
            do {
                devices = try await cli.read(["devices"])
                if initial && devices.isEmpty && macAvailable { useMac = true }
            } catch {
                if initial && macAvailable { useMac = true }
                devices = []
                usbIssue = error.localizedDescription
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
            await reloadRecipes()
            if !recipeProblem.isEmpty { failures.append(recipeProblem) }
            do {
                let status: Schedule = try await cli.read(["schedule", "status"])
                scheduled = status.enabled
            } catch { scheduled = nil; failures.append(error.localizedDescription) }
            if account == nil && !accountLocked {
                do { setAccount(try await cli.read(["account", "status", "--quiet"])) }
                catch { account = nil; if useAccount { invalidateProfiles() }; failures.append(error.localizedDescription) }
            }
            problem = failures.joined(separator: "\n")
            scanningAtLaunch = false
            if let queuedIPA {
                self.queuedIPA = nil
                Task { self.open(queuedIPA) }
            }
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

    // Refresh only the USB list on attachment changes. Never touch the
    // account, initiate pairing or retarget an operation during discovery.
    func observeDevices() async {
        guard !busy, registration == nil, !requestLogin else { return }
        do {
            let ids: [String] = try await cli.read(["device-ids"])
            guard !busy, registration == nil, !requestLogin else { return }
            usbIssue = ""
            guard Set(ids) != Set(devices.map(\.id)) else { return }
            let found: [Device] = try await cli.read(["devices"])
            guard !busy, registration == nil, !requestLogin else { return }
            let previous = deviceID
            devices = found
            if !destinationChosen && !found.isEmpty { useMac = false }
            if device == nil {
                if !previous.isEmpty && destinationChosen { deviceID = "" }
                else { deviceID = found.count == 1 ? found[0].id : "" }
            }
            if !useMac { problem = ""; message = "" }
        } catch {
            if !busy { usbIssue = "USB unavailable. Reconnect your iPhone or reinstall IPAly." }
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
        guard canOpen else { return }
        if scanningAtLaunch { queuedIPA = url; return }
        guard url.isFileURL, url.pathExtension.lowercased() == "ipa" else {
            problem = "Choose one local .ipa file."
            return
        }
        matchInstalled = false
        file = url
        libraries = []
        libraryDigests = []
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
            let result: Inspection = try await cli.read(["plan", file.path, "--mode", policy.mode, "--json", "--snapshot"])
            if !cancelled {
                inventory = result
                removed = policy == .strip ? Set(result.inventory.extensions.map(\.path)) : []
            }
        }
    }

    private func checkSigning(_ action: SigningAction, updateFrom: String? = nil, allowLoginReset: Bool = false) async throws {
        guard let file, configured, action == .export || action == primaryAction else { return }
        var args = [file.path, "--identity", identity, "--mode", policy.mode]
        args += overrideArgs
        if personalCopy {
            args += ["--personal-team", teamID]
            if action == .install && matchInstalled && adapt { args.append("--match-installed") }
        }
        if useMac {
            args.append("--mac")
        } else if action == .install {
            guard device != nil else { throw Failure("Connect and select an iPhone before installing.") }
            args += ["--device", deviceID]
            if remember && wifiRefresh { args.append("--wifi-refresh") }
            if remember && managed && renew { args.append("--auto-renew") }
        }
        args += profiles.flatMap { ["--profile", $0.path] }
        args += libraryArgs
        args += removed.sorted().flatMap { ["--remove-extension", $0] }
        let summary: Review = try await cli.read(["preflight"] + args)
        guard summary.inspected == inspected, summary.selected_build == inventory?.inventory.app.info.build,
              summary.retained == kept.map(\.path) else {
            throw Failure("Selected inputs changed. Reopen the IPA and select libraries again.")
        }
        if managed && summary.input_digest != preparedInputDigest {
            invalidateProfiles()
            throw Failure("The IPA or libraries changed since account preparation. Review registrations again.")
        }
        guard !cancelled else { return }
        guard summary.bundle_id == (preparedBundleID ?? inventory?.inventory.app.info.bundle_id),
              !managed || summary.team == teamID else {
            throw Failure("The app or signing team changed. Reopen this IPA.")
        }
        if summary.permissions.contains(where: \.needsReview), !confirmPermissions(summary.permissions) {
            message = "Cancelled before signing. Previously approved account changes remain."
            return
        }
        var updateFrom = updateFrom
        if !managed && action == .install {
            let phone: PhoneReview = try await cli.read(["phone-review", deviceID, summary.team, summary.bundle_id])
            guard !cancelled else { return }
            if let build = phone.installed_build {
                let storage = phone.storage_warning ? " Shared storage must remain compatible." : ""
                let details = "\(summary.bundle_id) · \(destinationLabel)\nTeam \(summary.team)\nInstalled build \(build) → selected build \(summary.selected_build ?? "Unknown")\n\(refreshChoice)\nThe app will be updated in place.\(storage)"
                guard confirmLocalUpdate(details) else { message = "Cancelled."; return }
                updateFrom = build
            }
        }
        canCancel = false
        let exporting = action == .export
        var command = [exporting ? "export" : "install"] + args + ["--confirm", summary.digest]
        var destination: URL?
        if exporting {
            guard let url = exportDestination, summary.bundle_id == targetIDs.first else {
                throw Failure("Check the export name and bundle ID again.")
            }
            destination = url
            command += ["--output", url.path]
        } else if action == .install && remember {
            command += ["--remember"]
        }
        if action == .install, let updateFrom {
            command.append("--update-from=\(updateFrom)")
            if allowLoginReset { command.append("--allow-login-reset") }
        }
        activity = exporting ? "Signing and exporting…" : updateFrom != nil ? "Updating on \(destinationLabel)…" : "Signing and installing on \(destinationLabel)…"
        if action == .macInstall, let bundle = inventory?.inventory.app {
            var name = (bundle.path as NSString).lastPathComponent
            if !selectedSuffix.isEmpty {
                name = (name as NSString).deletingPathExtension + "-" + selectedSuffix + ".app"
            }
            let target = MacWrapper.root.appendingPathComponent(name)
            if FileManager.default.fileExists(atPath: target.path) {
                let old: MacWrapper = try await cli.read(["mac-review", name])
                guard old.bundle_id == summary.bundle_id, old.team == summary.team else {
                    throw Failure("A different app or team owns this Mac destination. Nothing was replaced.")
                }
                try old.requireClosed()
                let alert = NSAlert()
                alert.messageText = "Replace " + name + "?"
                alert.informativeText = old.bundle_id + " · Installed build " + old.build + " · Selected build " + (summary.selected_build ?? "Unknown") + ". This replaces the installed app bundle. Keep a backup of important data."
                alert.addButton(withTitle: "Cancel")
                alert.addButton(withTitle: "Replace").hasDestructiveAction = true
                guard alert.runModal() == .alertSecondButtonReturn else { message = "Cancelled."; return }
                command += ["--replace-mac",old.digest]
            }
        }
        canCancel = action == .install
        let receipt = try await runTransfer(command, reload: action == .install)
        canCancel = false
        message = (exporting ? "Exported. " : updateFrom != nil ? "Updated. " : "Installed. ") + receipt.summary
        problem = receipt.warning ?? ""
        if let destination { exportedIPA = destination }
        else if action == .macInstall, let path = receipt.installed_app {
            let url = URL(fileURLWithPath: path)
            installedApp = url
            if openAfterInstall && !launch(url) {
                problem = "Installed, but macOS couldn’t open the app. Check its profile and compatibility."
            }
        }
        if action == .install { appendRecipeProblem() }
    }

    private func appendRecipeProblem() {
        if !recipeProblem.isEmpty { problem = [problem, recipeProblem].filter { !$0.isEmpty }.joined(separator: "\n") }
    }

    private func runTransfer(_ command: [String], reload: Bool) async throws -> Receipt {
        do {
            let receipt: Receipt = try await cli.read(command, confirmTransfer: { [weak self] in self?.readyForTransfer() == true }) { [weak self] status in self?.activity = status }
            canCancel = false
            if reload { await reloadRecipes() }
            return receipt
        } catch {
            canCancel = false
            if reload { await reloadRecipes() }
            throw error
        }
    }

    func manage(_ item: Recipe, forget: Bool, renew: [URL] = []) {
        guard !loadingRecipes, recipes.contains(where: { $0.key == item.key && $0.revision == item.revision }) else {
            problem = "Saved app changed. Review it again."
            return
        }
        let args = [item.key, "--revision", item.revision]
        perform(forget ? "Removing refresh data…" : "Refreshing on the paired device…") { [self] in
            if forget {
                do { try await cli.run(["forget"] + args) }
                catch { await reloadRecipes(); throw error }
                await reloadRecipes()
                message = "Refresh data removed."
            } else {
                canCancel = true
                let receipt = try await runTransfer(["refresh"] + args + renew.flatMap { ["--profile", $0.path] }, reload: true)
                canCancel = false
                message = "Refreshed. " + receipt.summary
                problem = receipt.warning ?? ""
            }
            appendRecipeProblem()
        }
    }
}



struct MacWrapper: Decodable, Identifiable, Sendable {
    let name, bundle_id, build, team, digest: String
    static let root = URL(fileURLWithPath: "/Applications/iOS", isDirectory: true)
    var id: String { digest }
    var url: URL { Self.root.appendingPathComponent(name) }
    @MainActor func requireClosed() throws {
        if !NSRunningApplication.runningApplications(withBundleIdentifier: bundle_id).isEmpty {
            throw Failure("Quit the installed app before continuing.")
        }
    }
}
