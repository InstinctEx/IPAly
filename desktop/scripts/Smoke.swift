import Foundation

@main
struct Smoke {
    @MainActor static func main() async throws {
        let cli = Bridge(executable: URL(fileURLWithPath: CommandLine.arguments[1]))
        let path = CommandLine.arguments[2]
        let main: Inspection = try await cli.read(["plan", path, "--json"])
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
        let directory = URL(fileURLWithPath: path).deletingLastPathComponent()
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
        model.libraries = [directory.appendingPathComponent("Example.dylib")]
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
        model.matchInstalled = false
        model.file = directory.appendingPathComponent("changed.ipa")
        model.adapt = false
        precondition(model.requiresExtensionDecision)
        model.adapt = true
        model.chooseExtensions(removing: [inspection.inventory.extensions[0].path], separate: true)
        precondition(model.expectedIDs.count == 2 && model.policy == .separate)
        model.chooseExtensions(removing: Set(inspection.inventory.extensions.map(\.path)))
        precondition(model.readyForRegistration)
        model.begin()
        try await until { !model.busy }
        guard let request = model.registration else { throw Failure(model.problem) }
        model.approve(request)
        try await until { !model.busy }
        precondition(!model.managed && model.profiles.isEmpty && model.problem.contains("changed"))
        model.file = URL(fileURLWithPath: path)
        model.begin()
        try await until { !model.busy }
        guard let next = model.registration else { throw Failure(model.problem) }
        model.remember = true
        model.renew = true
        model.wifiRefresh = true
        model.approve(next)
        try await until { !model.busy }
        precondition(model.scheduled == false && launches.isEmpty && model.registration == nil)
        precondition(model.message.hasPrefix("Installed.") && model.problem.isEmpty)
        let changes: [(Workbench) -> Void] = [
            { $0.libraries = [] },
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
                model.libraries = [directory.appendingPathComponent("Example.dylib")]
                model.begin()
                try await until { !model.busy }
                guard let request = model.registration else { throw Failure(model.problem) }
                model.approve(request)
                try await until { !model.busy }
            }
            model.renew = true
            change(model)
            precondition(!model.configured && !model.managed && model.identity.isEmpty)
            precondition(model.renew == [0, 1, 3, 4, 5].contains(index))
        }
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
    }
}
