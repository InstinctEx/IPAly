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
                    for url in model.choose(ext, multiple: true, title: title) where !urls.contains(url) {
                        urls.append(url)
                    }
                }.accessibilityLabel("Add \(title)")
            }
            ForEach(urls, id: \.self) { url in
                HStack {
                    Text(url.lastPathComponent).lineLimit(1).truncationMode(.middle).help(url.path)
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
    let policy: Policy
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
            let retained = inv.extensions.filter { !removed.contains($0.path) }
            let count = 1 + (policy == .separate ? retained.count : 0)
            LabeledContent("Potential new App IDs", value: result.plan.new_registrations_max == nil ? "Unknown" : "0–\(count)")
            Text("Capacity is checked when you start.").font(.caption).foregroundStyle(.secondary)
            ForEach(inv.extensions, id: \.path) { item in
                LabeledContent(item.title, value: removed.contains(item.path) ? "Removed from copy" : item.info.bundle_id ?? "Unknown ID")
            }
            DisclosureGroup("\(inv.frameworks.count) \(inv.frameworks.count == 1 ? "framework" : "frameworks") · \(inv.libraries.count) \(inv.libraries.count == 1 ? "library" : "libraries")") {
                ForEach(inv.frameworks + inv.libraries, id: \.self) { Text($0).font(.caption) }
            }
            let warnings = result.plan.visibleWarnings(removing: policy == .separate ? Set(inv.extensions.map(\.path)) : removed)
            ForEach(warnings.indices, id: \.self) { index in
                Label(warnings[index], systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.orange)
            }
        }.textSelection(.enabled).padding(18).background(.background, in: RoundedRectangle(cornerRadius: 14))
    }
}

struct LibrarySheet: View {
    @ObservedObject var model: Workbench
    @Environment(\.dismiss) var dismiss
    @LocalState private var selected: Recipe?
    @LocalState private var forget = false
    @LocalState private var renewed = [URL]()
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Saved apps").font(.title.bold())
            Text("Reconnect your original device. Choose replacement profiles below for a manual update.")
                .foregroundStyle(.secondary)
            ScheduledStatus(model: model)
            Text("Within 48 hours of expiry, opted-in apps can renew their existing profiles using your Apple Account. Connect via USB or authorized Wi-Fi. Apps using local profiles need a newer matching profile.")
                .font(.caption).foregroundStyle(.secondary)
            if model.recipes.isEmpty {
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
                        if recipe.paused { Text("Paused · refreshing can reinstall an older saved version.").foregroundStyle(.orange) }
                        HStack {
                            Button("Refresh…") { forget = false; selected = recipe }
                            Button("Forget…") { forget = true; selected = recipe }
                        }
                    }.padding(.vertical, 6)
                }
                Inputs(title: "Replacement profiles · main first", ext: "mobileprovision", urls: $renewed, model: model)
            }
            HStack { Spacer(); Button("Done") { dismiss() }.keyboardShortcut(.cancelAction) }
        }.frame(width: 480, height: 550).padding(24)
        .alert(forget ? "Delete local refresh data?" : "Sign and reinstall?", isPresented: Binding(get: { selected != nil }, set: { if !$0 { selected = nil } }), presenting: selected) { item in
            Button(forget ? "Forget" : "Refresh", role: forget ? .destructive : nil) {
                dismiss()
                model.manage(item, forget: forget, renew: renewed)
            }
            Button("Cancel", role: .cancel) {}
        } message: { item in
            Text("\(item.bundle_id) on device …\(item.device.suffix(6)). " + (forget ? "The installed app stays on your device." : "Team \(item.team) · \(item.options.policy). Added libraries: \(item.libraries.isEmpty ? "None" : item.libraries.joined(separator: ", ")). Uses \(renewed.isEmpty ? (item.options.auto_renew == true ? "Apple Account" : "saved") : "replacement") profiles. No new registrations. \(item.paused ? "May restore an older version and resume automatic refresh." : "")"))
        }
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
                Text(!separate || count == 0 ? "1 App ID" : "Up to \(1 + count) App IDs").foregroundStyle(.secondary)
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
                    Inputs(title: "Custom libraries", ext: "dylib", urls: $model.libraries, model: model)
                    Text("Selected libraries load when the app starts. Use trusted code only. Matching libraries replace the embedded version in the working copy.").font(.caption).foregroundStyle(.secondary)
                }
            }.formStyle(.grouped).disabled(model.busy)
            HStack {
                if !model.problem.isEmpty { Text(model.problem).foregroundStyle(.orange).lineLimit(3) }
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
