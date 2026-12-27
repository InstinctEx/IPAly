import Foundation

@main
struct Smoke {
    @MainActor static func main() async throws {
        let cli = Bridge(executable: URL(fileURLWithPath: CommandLine.arguments[1]))
        let path = CommandLine.arguments[2]
        let main: Inspection = try await cli.read(["plan", path, "--json", "--snapshot"])
        precondition(main.plan.ids_requested == ["org.example.app"])
        precondition(main.inventory.extensions.count == 2 && main.plan.warnings.count == 2)
        let kept = main.plan.visibleWarnings(removing: ["Payload/Example.app/Extensions/Widget.appex"])
        precondition(kept.count == 1 && kept[0].contains("Share"))
        let separate: Inspection = try await cli.read(["plan", path, "--mode", "separate-profiles", "--json"])
        precondition(separate.plan.new_registrations_max == 3)
        do {
            try await cli.run(["plan", path + ".missing"])
            preconditionFailure("Missing input accepted")
        } catch is Failure {}
        if CommandLine.arguments.contains("--scan") {
            let _: [Device] = try await cli.read(["devices"])
            let _: [String] = try await cli.read(["identities"])
            let _: [Recipe] = try await cli.read(["refresh-list"])
            let _: Schedule = try await cli.read(["schedule", "status"])
        }
        let saved = try JSONDecoder().decode(Recipe.self, from: Data(#"{"key":"example","revision":"version","bundle_id":"org.example","build":"43","team":"TEST","device":"fixture","options":{"separate":true,"remove_extensions":false,"remove_paths":["PlugIns/Widget.appex"],"wifi_refresh":true,"auto_renew":true,"customization":{"debug":true}},"paused":true,"libraries":[],"expires":4000000000}"#.utf8))
        precondition(saved.build == "43" && saved.options.policy.contains("Separate profiles") && saved.options.policy.contains("Widget.appex"))
        precondition(saved.options.customization?.debug == true && saved.options.wifi_refresh == true && saved.options.auto_renew == true)
        let status = try JSONDecoder().decode(Schedule.self, from: Data(#"{"enabled":true,"last":{"checked_at":100,"refreshed":1,"disconnected":0,"failed":3,"paused":1,"needs_unlock":1,"unchanged":1,"provider_changed":1}}"#.utf8))
        for reason in ["Unlock Keychain", "expiry unchanged", "Provider setup changed"] {
            precondition(status.last?.outcome.contains(reason) == true)
        }
        let directory = URL(fileURLWithPath: path).deletingLastPathComponent()
        let selector = Workbench(cli: cli)
        for example in [URL(fileURLWithPath: path).lastPathComponent, "missing.ipa", "duplicate.ipa", "outside.ipa", "nested.ipa"] {
            selector.open(directory.appendingPathComponent(example))
            try await until { !selector.busy }
            precondition(selector.extensions.count == 2)
            selector.chooseExtensions(removing: [], separate: true)
            try await until { !selector.busy }
            if example == "nested.ipa" { precondition(!selector.selectionValid); continue }
            if example == URL(fileURLWithPath: path).lastPathComponent {
                precondition(selector.selectionValid && selector.inventory?.plan.new_registrations_max == 3)
                continue
            }
            precondition(!selector.canStart && !selector.selectionValid && selector.inventory?.plan.new_registrations_max == nil)
            selector.chooseExtensions(removing: [selector.extensions.first { $0.path.contains("Widget") }!.path], separate: true)
            try await until { !selector.busy }
            precondition(selector.selectionValid && selector.inventory?.plan.new_registrations_max == 2)
            selector.chooseExtensions(removing: [], separate: true)
            try await until { !selector.busy }
            precondition(!selector.selectionValid)
        }
        try await accountSmoke(directory)
        try await modelSmoke(directory, path: path, inspection: main)
        print("Desktop bridge and account smoke tests passed")
    }
    @MainActor private static func until(_ condition: () -> Bool) async throws {
        let deadline = ContinuousClock.now + .seconds(5)
        while !condition() {
            guard ContinuousClock.now < deadline else { throw Failure("Smoke test timed out") }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    @MainActor private static func accountSmoke(_ directory: URL) async throws {
        let login = ["email": "fixture@example.invalid", "password": "synthetic-password"]
        for mode in ["direct", "remote", "trusted", "sms", "error", "diagnostic", "recovery", "timeout", "cancel"] {
            let helper = AccountLogin(executable: directory.appendingPathComponent(mode == "cancel" ? "trusted" : mode), timeout: mode == "timeout" ? .milliseconds(200) : .seconds(5))
            var ready = false
            let completed: (AccountEvent) -> Void = { event in ready = event.event == "ready" && event.teams?.count == 1 }
            helper.submit(login, provider: mode == "remote" ? "https://fixture.example.invalid" : "local", ready: completed)
            if mode == "cancel" {
                try await until { helper.challenged }
                helper.stop()
                try await Task.sleep(for: .milliseconds(100))
                precondition(!ready && !helper.challenged && !helper.waiting && helper.problem.isEmpty)
            } else if mode == "recovery" {
                try await until { helper.problem.contains("-29004") }
                helper.checkAuthentication(reset: false)
                try await until { !helper.waiting && helper.problem.contains("-29004") }
                helper.checkAuthentication(reset: true)
                try await until { !helper.waiting && !helper.authenticationNotice.isEmpty }
                precondition(helper.authenticationNotice.contains("Sign in to verify"))
                precondition(helper.problem.isEmpty && !ready)
            } else if mode == "error" || mode == "diagnostic" || mode == "timeout" {
                try await until { !helper.problem.isEmpty }
                precondition(!ready && !helper.waiting && !helper.problem.contains("synthetic-password"))
                if mode == "timeout" { precondition(helper.problem.contains("timed out")) }
                if mode == "diagnostic" { precondition(helper.problem.contains("HTTP 401")) }
            } else {
                if mode != "direct" && mode != "remote" {
                    try await until { helper.challenged }
                    precondition(!helper.sms)
                    if mode == "sms" {
                        precondition(helper.numbers.first?.suffix == "12")
                        helper.submit(["method": "sms", "number": "1"], ready: completed)
                        try await until { helper.sms }
                    }
                    helper.submit(["code": "123456"], ready: completed)
                }
                try await until { ready }
                precondition(!helper.waiting && !helper.challenged)
            }
            helper.stop()
        }
    }

    @MainActor private static func modelSmoke(_ directory: URL, path: String, inspection: Inspection) async throws {
        var launches = [URL]()
        let model = Workbench(cli: Bridge(executable: directory.appendingPathComponent("model"))) {
            launches.append($0)
            return true
        }
        model.scan(initial: true)
        try await until { !model.busy }
        precondition(model.accountLocked && model.account == nil && model.useMac == model.macAvailable)
        model.unlockAccount()
        try await until { !model.busy }
        precondition(!model.accountLocked && model.teamID == "TEST")
        model.scan()
        try await until { !model.busy }
        precondition(model.account != nil && !model.accountLocked)
        let connected = directory.appendingPathComponent("model.connected")
        try Data().write(to: connected)
        await model.observeDevices()
        precondition(model.deviceID == "fixture" && !model.useMac)
        try FileManager.default.removeItem(at: connected)
        model.file = directory.appendingPathComponent("changed.ipa")
        model.inventory = inspection
        model.devices = [Device(id: "fixture", name: "Synthetic phone", version: "test")]
        model.deviceID = "fixture"
        model.changeLibraries([directory.appendingPathComponent("Example.dylib")])
        try await until { !model.busy }
        model.file = directory.appendingPathComponent("stale.ipa")
        model.begin()
        try await until { !model.busy }
        precondition(model.registration == nil && model.problem.contains("changed"))
        model.file = directory.appendingPathComponent("changed.ipa")
        precondition(model.sharesProfile && model.readyForRegistration && model.expectedIDs.count == 1)
        model.begin()
        try await until { !model.busy }
        guard let shared = model.registration else { throw Failure(model.problem) }
        precondition(shared.plan.personal && shared.plan.new_ids.count == 1 && model.kept.count == 2)
        model.approve(shared)
        try await until { !model.busy }
        precondition(model.problem.contains("changed"))
        model.file = directory.appendingPathComponent("update.ipa")
        model.begin()
        try await until { !model.busy }
        guard let update = model.registration else { throw Failure(model.problem) }
        precondition(update.plan.installed_build == "42" && !update.plan.changesAccount)
        precondition(update.plan.ids == ["org.example.app"])
        model.matchInstalled = true
        model.begin()
        try await until { !model.busy }
        guard let matched = model.registration else { throw Failure(model.problem) }
        precondition(matched.plan.ids == ["org.example.app.TEST"])
        model.approve(matched)
        try await until { !model.busy }
        precondition(model.message.hasPrefix("Updated.") && model.problem.isEmpty)
        precondition(model.recipes.first?.paused == true && model.unreadableRecipes == 1)
        let before = model.recipes[0]
        try Data().write(to: directory.appendingPathComponent("advanced"))
        await model.reloadRecipes()
        precondition(model.recipes[0].expires > before.expires)
        model.manage(before, forget: true)
        precondition(!model.busy && model.problem.contains("changed"))
        try FileManager.default.removeItem(at: directory.appendingPathComponent("paused"))
        let interrupted = directory.appendingPathComponent("interrupted")
        try Data().write(to: interrupted)
        await model.reloadRecipes()
        precondition(!model.recipes[0].paused)
        model.begin()
        try await until { !model.busy }
        model.approve(model.registration!)
        try await until { !model.busy }
        precondition(model.problem.contains("interrupted") && model.recipes[0].paused)
        try FileManager.default.removeItem(at: interrupted)
        let unavailable = directory.appendingPathComponent("unavailable")
        model.manage(model.recipes[0], forget: false, renew: [directory.appendingPathComponent("replacement.mobileprovision")])
        try await until { !model.busy }
        precondition(model.message.hasPrefix("Refreshed.") && model.problem.contains("Expiry unchanged"))
        precondition(!model.recipeProblem.isEmpty && model.recipes.isEmpty && model.problem.contains("Storage unavailable"))
        try FileManager.default.removeItem(at: unavailable)
        model.matchInstalled = false
        model.file = directory.appendingPathComponent("changed.ipa")
        model.adapt = false
        precondition(model.requiresExtensionDecision)
        model.adapt = true
        model.file = URL(fileURLWithPath: path)
        model.chooseExtensions(removing: [inspection.inventory.extensions[0].path], separate: true)
        try await until { !model.busy }
        precondition(model.inventory?.plan.new_registrations_max == 2)
        precondition(model.expectedIDs.count == 2 && model.policy == .separate)
        model.chooseExtensions(removing: Set(inspection.inventory.extensions.map(\.path)))
        try await until { !model.busy }
        model.file = directory.appendingPathComponent("changed.ipa")
        precondition(model.readyForRegistration)
        model.begin()
        try await until { !model.busy }
        guard let request = model.registration else { throw Failure(model.problem) }
        model.approve(request)
        try await until { !model.busy }
        precondition(!model.managed && model.profiles.isEmpty && model.problem.contains("changed"))
        model.file = URL(fileURLWithPath: path)
        let ready = model.account!
        let signedOut = try JSONDecoder().decode(AccountEvent.self, from: Data(#"{"event":"empty"}"#.utf8))
        model.setAccount(signedOut)
        model.remember = true
        model.renew = true
        model.wifiRefresh = true
        model.setAccount(ready, newLogin: true)
        var confirmations = 0
        model.confirmRenewal = { _, team in
            precondition(team == "TEST")
            confirmations += 1
            return confirmations == 1 ? nil : true
        }
        model.begin()
        try await until { !model.busy }
        precondition(model.message == "Cancelled." && model.renewalNeedsReview && model.registration == nil)
        model.begin()
        try await until { !model.busy }
        guard let next = model.registration else { throw Failure(model.problem) }
        precondition(confirmations == 2 && next.refreshChoice.contains("Apple") && !model.renewalNeedsReview)
        model.approve(next)
        try await until { !model.busy }
        precondition(model.scheduled == false && launches.isEmpty && model.registration == nil)
        precondition(model.message.hasPrefix("Installed.") && model.problem.isEmpty)
        let changes: [(Workbench) -> Void] = [
            { $0.changeLibraries([]) },
            { $0.deviceID = "other" },
            { $0.useMac = true },
            { $0.teamID = "OTHER" },
            { $0.policy = .main },
            { $0.removed = [] },
            { $0.useAccount = false },
            { $0.file = directory.appendingPathComponent("other.ipa") },
            { model in
                model.setAccount(model.account!, newLogin: true)
            },
        ]
        for (index, change) in changes.enumerated() {
            if !model.managed {
                model.file = URL(fileURLWithPath: path)
                model.useAccount = true
                model.useMac = false
                model.policy = .strip
                model.removed = Set(inspection.inventory.extensions.map(\.path))
                model.teamID = "TEST"
                model.deviceID = "fixture"
                model.changeLibraries([directory.appendingPathComponent("Example.dylib")])
                try await until { !model.busy }
                model.begin()
                try await until { !model.busy }
                guard let request = model.registration else { throw Failure(model.problem) }
                model.approve(request)
                try await until { !model.busy }
            }
            model.renew = true
            change(model)
            try await until { !model.busy }
            precondition(!model.configured && !model.managed && model.identity.isEmpty)
            precondition(model.renew == [0, 1, 3, 4, 5, 8].contains(index))
            if index == 8 { precondition(model.renewalNeedsReview) }
        }
        let alternate = try JSONDecoder().decode(AccountEvent.self, from: Data(#"{"event":"ready","email":"other@example.invalid","teams":[{"id":"TEST","name":"Example"}]}"#.utf8))
        for state in [#"{"event":"locked"}"#, #"{"event":"ready","expired":true}"#] {
            model.setAccount(try JSONDecoder().decode(AccountEvent.self, from: Data(state.utf8)))
            model.setAccount(ready)
            precondition(model.renew && model.renewalNeedsReview)
        }
        model.setAccount(alternate)
        precondition(model.renewalNeedsReview)
        model.confirmRenewal = { email, _ in
            precondition(email == "other@example.invalid")
            return false
        }
        model.remember = true
        model.begin()
        try await until { !model.busy }
        precondition(!model.renew && model.registration?.refreshChoice.contains("Local") == true)
        model.registration = nil
        model.setAccount(ready)
        var exports: [String] = []
        model.chooseExport = { _, id in exports.append(id); return nil }
        model.matchInstalled = true
        model.start(.export)
        try await until { !model.busy }
        precondition(exports.isEmpty && model.problem.contains("Turn off"))
        model.matchInstalled = false
        for suffix in ["", "copy"] {
            model.bundleSuffix = suffix
            model.start(.export)
            try await until { !model.busy }
            precondition(model.message == "Cancelled.")
        }
        precondition(exports == ["org.example.app", "org.example.app.copy"])
        model.useAccount = false
        model.remember = false
        model.identity = "local"
        model.profiles = [directory.appendingPathComponent("profile.mobileprovision")]
        let loss = directory.appendingPathComponent("loss")
        try Data().write(to: loss)
        model.confirmPermissions = { reports in
            precondition(reports.first?.summary.contains("App Groups") == true)
            return false
        }
        model.begin()
        try await until { !model.busy }
        precondition(model.message.contains("Cancelled before signing"))
        try FileManager.default.removeItem(at: loss)
        var approved = false
        model.confirmLocalUpdate = { details in
            precondition(details.contains("42") && details.contains("43"))
            return approved
        }
        model.begin()
        try await until { !model.busy }
        precondition(model.message == "Cancelled.")
        approved = true
        model.begin()
        try await until { !model.busy }
        precondition(model.message.hasPrefix("Updated.") && model.problem.contains("expiry"))
        model.useAccount = true
        if model.macAvailable {
            model.useMac = true
            model.deviceID = ""
            model.file = URL(fileURLWithPath: path)
            precondition(model.readyForRegistration)
            model.begin()
            try await until { !model.busy }
            precondition(model.registration == nil && model.configured && model.managed && !model.remember && !model.renew)
            precondition(model.installedApp?.path == "/Applications/iOS/Example.app" && model.problem.isEmpty)
            precondition(launches.count == 1 && launches.first == model.installedApp)
            model.openAfterInstall = false
            model.start(.macInstall)
            try await until { !model.busy }
            precondition(model.message.hasPrefix("Installed.") && launches.count == 1)
            model.start(.macInstall)
            model.cancel()
            try await until { !model.busy }
            precondition(model.message == "Cancelled." && model.installedApp == nil && launches.count == 1)
        }
        model.logout()
        try await until { !model.busy }
        precondition(model.problem.contains("incomplete") && model.providerChanged && !model.canStart && !model.managed)
    }
}
