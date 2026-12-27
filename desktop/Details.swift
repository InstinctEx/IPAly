import SwiftUI

struct Inputs: View {
    let title, ext: String
    @Binding var urls: [URL]
    let model: Workbench
    var body: some View {
        VStack(alignment: .leading) {
            HStack {
                Text(title).fontWeight(.medium)
                Spacer()
                Button("Add…") {
                    let additions = model.choose(ext, multiple: true, title: title).filter { !urls.contains($0) }
                    if !additions.isEmpty { urls += additions }
                }.accessibilityLabel("Add \(title)")
            }
            ForEach(urls, id: \.self) { url in
                HStack {
                    Text(url.lastPathComponent).lineLimit(2).truncationMode(.middle).help(url.path).textSelection(.enabled)
                    Spacer()
                    Button { urls.removeAll { $0 == url } } label: { Image(systemName: "minus.circle") }
                        .buttonStyle(.plain).accessibilityLabel("Remove \(url.lastPathComponent)")
                }
            }
        }
    }
}

struct InventoryCard: View {
    let result: Inspection
    let useAccount: Bool
    let removed: Set<String>
    var body: some View {
        let inv = result.inventory
        VStack(alignment: .leading, spacing: 11) {
            HStack {
                Text(inv.app.title).font(.title2.bold())
                Spacer()
                Text(String(format: "%.1f ms", result.inspection_ms)).font(.caption.monospacedDigit()).foregroundStyle(.secondary)
            }
            Text(inv.app.info.bundle_id ?? "Unknown bundle ID").font(.body.monospaced())
            Text("Version \(inv.app.info.version ?? "unknown")  ·  Minimum iOS \(inv.app.info.minimum_os ?? "unknown")")
                .foregroundStyle(.secondary)
            Divider()
            if useAccount {
                LabeledContent("Valid candidate IDs", value: String(result.plan.ids_requested.count))
                LabeledContent("Potential new App IDs", value: result.plan.new_registrations_max.map { "0–\($0)" } ?? "Unknown")
                Text("Remaining capacity is unknown until account lookup.").font(.caption)
            } else {
                Text("Local profiles use existing IDs. No registrations.")
            }
            ForEach(inv.extensions, id: \.path) { item in
                LabeledContent(item.title, value: removed.contains(item.path) ? "Removed from copy" : item.info.bundle_id ?? "Unknown ID")
            }
            DisclosureGroup("\(inv.frameworks.count) \(inv.frameworks.count == 1 ? "framework" : "frameworks") · \(inv.libraries.count) \(inv.libraries.count == 1 ? "library" : "libraries")") {
                ForEach(inv.frameworks + inv.libraries, id: \.self) { Text($0).font(.caption) }
            }
            let warnings = result.plan.warnings
            ForEach(warnings.indices, id: \.self) { index in
                Label(warnings[index], systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.primary)
            }
        }.textSelection(.enabled).padding(18).background(.background, in: RoundedRectangle(cornerRadius: 14))
    }
}

struct LibrarySheet: View {
    @ObservedObject var model: Workbench
    @Environment(\.dismiss) var dismiss
    @LocalState private var selected: Recipe?
    @LocalState private var forget = false
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Saved apps").font(.title.bold())
            Text("Reconnect the original device. Review a saved app to choose replacement profiles.")
                .foregroundStyle(.secondary)
            ScheduledStatus(model: model)
            Text("Within 48 hours of expiry, opted-in apps can renew their existing profiles using your Apple Account. Connect via USB or authorized Wi-Fi. Apps using local profiles need a newer matching profile.")
                .font(.caption).foregroundStyle(.secondary)
            if model.unreadableRecipes > 0 {
                Label("\(model.unreadableRecipes) unreadable saved app(s) skipped. Their files were left untouched.", systemImage: "exclamationmark.triangle")
            }
            if model.loadingRecipes { ProgressView("Loading saved apps…") }
            else if !model.recipeProblem.isEmpty {
                Text(model.recipeProblem)
                Button("Try again") { Task { await model.reloadRecipes() } }
            } else if model.recipes.isEmpty && model.unreadableRecipes == 0 {
                ContentUnavailableView("No saved apps", systemImage: "clock", description: Text("Enable Save inputs for refresh before installing."))
            } else {
                List(model.recipes) { recipe in
                    VStack(alignment: .leading, spacing: 6) {
                        Text(recipe.bundle_id).font(.headline)
                        Text("Device …\(recipe.device.suffix(6))  ·  Expires \(Date(timeIntervalSince1970: recipe.expires).formatted())")
                        if recipe.options.auto_renew == true {
                            Label("Apple Account renewal", systemImage: "person.crop.circle")
                                .font(.caption).foregroundStyle(.secondary)
                        }
                        if recipe.paused { Text("Paused · refreshing can reinstall an older saved version.").foregroundStyle(.primary) }
                        HStack {
                            Button("Refresh…") { forget = false; selected = recipe }.accessibilityLabel("Refresh " + recipe.bundle_id)
                            Button("Forget…") { forget = true; selected = recipe }.accessibilityLabel("Forget " + recipe.bundle_id)
                        }
                    }.padding(.vertical, 6)
                }
            }
            HStack { Spacer(); Button("Done") { dismiss() }.keyboardShortcut(.cancelAction) }
        }.frame(width: 480, height: 550).padding(24)
        .task { await model.reloadRecipes() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            Task { await model.reloadRecipes() }
        }
        .sheet(item: $selected) { item in
            RecipeReview(model: model, item: item, forget: forget) { profiles in
                selected = nil
                dismiss()
                model.manage(item, forget: forget, renew: profiles)
            }.id(item.revision)
        }
    }
}

private struct RecipeReview: View {
    @ObservedObject var model: Workbench
    let item: Recipe
    let forget: Bool
    let confirm: ([URL]) -> Void
    @Environment(\.dismiss) private var dismiss
    @LocalState private var renewed = [URL]()
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(forget ? "Delete local refresh data?" : "Sign and reinstall?").font(.title2.bold())
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    Text(item.bundle_id).font(.headline)
                    Text("Build \(item.build ?? "Unknown") · Team \(item.team) · Device …\(item.device.suffix(6))")
                    Text("Expires \(Date(timeIntervalSince1970: item.expires).formatted())")
                    if forget {
                        Text("Delete this app’s saved inputs and stop its refreshes. The installed app stays on your device.")
                    } else {
                        Text(item.options.policy)
                        LabeledContent("Debugger attachment", value: item.options.customization?.debug == true ? "Requested" : "Off")
                        LabeledContent("Connection", value: item.options.wifi_refresh == true ? "USB or paired Wi-Fi" : "USB only")
                        LabeledContent("Saved renewal", value: item.options.auto_renew == true ? "Apple Account" : "Local profiles")
                        Text("Libraries · " + (item.libraries.isEmpty ? "None" : item.libraries.joined(separator: ", ")))
                        if item.paused { Label("May restore an older version and resume scheduled refresh.", systemImage: "exclamationmark.triangle") }
                        Text("No new registrations. To change saved settings, reopen the IPA and update with Save inputs enabled.")
                        Inputs(title: "Replacement profiles · main first", ext: "mobileprovision", urls: $renewed, model: model)
                        Text(renewed.isEmpty ? (item.options.auto_renew == true ? "Renew with Apple now." : "Use saved profiles now.") : "Use these replacements now. Saved renewal settings stay the same.")
                    }
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
            HStack {
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Spacer()
                Button(forget ? "Forget" : "Refresh", role: forget ? .destructive : nil) { confirm(renewed) }
            }
        }.padding(24).frame(width: 470, height: forget ? 280 : 510)
    }
}

struct ExtensionSelection: View {
    @ObservedObject var model: Workbench
    @Environment(\.dismiss) private var dismiss
    @LocalState private var removed = Set<String>()
    @LocalState private var separate = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Keep extensions").font(.title2.bold())
            let singleAllowed = !model.useAccount || model.adapt
            let count = model.extensions.count - removed.count
            Toggle("Use separate profiles", isOn: $separate).disabled(!singleAllowed || count == 0)
            Text(count == 0 ? "Only the main app will be installed." : separate ? "Each kept extension needs its own profile." : model.useAccount ? "All kept extensions share one profile. iOS may reject the install or disable features." : "Your profile must cover each kept extension.").foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            HStack {
                Button("Keep all") { removed = [] }
                Button("Remove all") { removed = Set(model.extensions.map(\.path)) }
                Spacer()
                Text(model.useAccount ? "Done checks the selected IDs." : "No registrations.").foregroundStyle(.secondary)
            }
            List(model.extensions, id: \.path) { item in
                Toggle(isOn: Binding(get: { !removed.contains(item.path) }, set: { keep in
                    if keep { removed.remove(item.path) } else { removed.insert(item.path) }
                })) {
                    VStack(alignment: .leading) {
                        Text(item.title).fontWeight(.medium)
                        Text(item.info.bundle_id ?? item.path).font(.caption).foregroundStyle(.secondary)
                    }.padding(.vertical, 4)
                }
            }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Done") { model.chooseExtensions(removing: removed, separate: separate); dismiss() }.keyboardShortcut(.defaultAction)
            }
        }.onAppear {
            removed = model.removed
            separate = model.policy == .separate || (model.useAccount && !model.adapt)
        }.padding(24).frame(width: 460, height: 470)
    }
}

struct SigningSettings: View {
    @ObservedObject var model: Workbench
    @Environment(\.dismiss) private var dismiss
    @LocalState private var signIn = false
    var body: some View {
        VStack {
            Form {
                Section("Signing") {
                    Picker("Source", selection: $model.useAccount) {
                        Text("Apple Account").tag(true)
                        Text("Local profiles").tag(false)
                    }
                    if model.useAccount {
                        AccountPanel(model: model, signIn: $signIn)
                        Toggle("Adapt unsupported permissions", isOn: $model.adapt)
                        if !model.useMac && model.adapt {
                            Toggle("Match installed team suffix", isOn: $model.matchInstalled)
                            Text("Off keeps the original bundle ID. Turn on only to update an existing team-suffixed app. Resets when you open another IPA.").font(.caption).foregroundStyle(.secondary)
                        }
                        Text("Apple must allow the selected ID. IPAly won’t substitute another ID. Shared login and push notifications may be unavailable.").font(.caption).foregroundStyle(.secondary)
                    } else {
                        Picker("Identity", selection: $model.identity) {
                            Text("Choose identity").tag("")
                            ForEach(model.identities, id: \.self) { Text("Apple Development · …\($0.suffix(8))").tag($0) }
                        }
                        Inputs(title: "Profiles · main first", ext: "mobileprovision", urls: $model.profiles, model: model)
                    }
                }
                if model.useAccount && model.adapt {
                    DisclosureGroup("App identity and debugging") {
                        if !model.matchInstalled {
                            TextField("Bundle ID suffix", text: $model.bundleSuffix, prompt: Text("Optional"))
                            if !model.selectedSuffix.isEmpty {
                                Text("Separate copy · " + (model.targetIDs.first ?? "Choose an IPA")).font(.caption)
                            }
                        }
                        TextField("Display name", text: $model.customName, prompt: Text("Original name"))
                        Toggle("Allow debugger attachment", isOn: $model.allowDebugging)
                        Text("Use only with trusted development builds. A suffix creates a separate app with its own data. These choices reset with the next IPA.").font(.caption).foregroundStyle(.secondary)
                    }
                }
                Section("Installation") {
                    if model.useMac {
                        MacInstallations()
                        Toggle("Open after install", isOn: $model.openAfterInstall)
                    } else {
                        InstalledAppsButton(model: model)
                        Toggle("Save inputs for refresh", isOn: $model.remember)
                        if model.remember {
                            Toggle("Allow paired Wi-Fi for refresh", isOn: $model.wifiRefresh)
                            if model.useAccount { Toggle("Renew profiles with Apple", isOn: $model.renew) }
                        }
                    }
                    Inputs(title: "Custom libraries", ext: "dylib", urls: Binding(get: { model.libraries }, set: model.changeLibraries), model: model)
                    Text("Selected libraries load when the app starts. Use trusted code only. Matching libraries replace the embedded version in the working copy.").font(.caption).foregroundStyle(.secondary)
                }
            }.formStyle(.grouped).disabled(model.busy)
            HStack {
                if !model.problem.isEmpty { Text(model.problem).foregroundStyle(.primary).lineLimit(3) }
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction)
            }.padding([.horizontal, .bottom], 20)
        }.frame(width: 470, height: 520)
        .sheet(isPresented: $signIn) {
            SignInSheet(initialProvider: model.account?.provider) { model.setAccount($0, newLogin: true) }
        }
    }
}

private struct MacInstallations: View {
    @LocalState private var choices: [MacWrapper] = []
    @LocalState private var selected: MacWrapper?
    @LocalState private var problem = ""
    @LocalState private var busy = false
    var body: some View {
        VStack(alignment: .leading) {
            Button("Manage installed Mac apps…") {
                busy = true
                Task {
                    defer { busy = false }
                    do {
                        choices = try await Bridge().read(["mac-apps"])
                        problem = choices.isEmpty ? "No supported IPAly wrappers found." : ""
                    } catch { problem = error.localizedDescription }
                }
            }.disabled(busy)
            ForEach(choices) { app in
                HStack {
                    VStack(alignment:.leading) {
                        Text(app.name).lineLimit(1)
                        Text(app.bundle_id + " · " + app.build).font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("Move to Trash…",role:.destructive) { selected = app }.disabled(busy)
                }
            }
            if !problem.isEmpty { Text(problem).font(.caption) }
        }.alert("Move installed app to Trash?", isPresented: Binding(get:{selected != nil}, set:{ if !$0 {selected = nil} }), presenting:selected) { app in
            Button("Cancel", role:.cancel) {}
            Button("Move to Trash", role:.destructive) {
                busy = true
                Task {
                    defer {busy = false}
                    do {
                        let current: MacWrapper = try await Bridge().read(["mac-review",app.name])
                        guard current.digest == app.digest else { throw Failure("The installed app changed. Review it again.") }
                        try app.requireClosed()
                        try FileManager.default.trashItem(at: app.url, resultingItemURL:nil)
                        choices.removeAll { $0.id == app.id }
                        problem = "Moved " + app.name + " to Trash."
                    } catch { problem = error.localizedDescription }
                }
            }
        } message: { app in
            Text(app.url.path + " · " + app.bundle_id + ". The source IPA and iPhone apps stay in place.")
        }
    }
}
