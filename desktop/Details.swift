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
    @Binding var removed: Set<String>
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
            LabeledContent("Potential new App IDs", value: result.plan.new_registrations_max.map { "0–\($0)" } ?? "Unknown")
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("Potential new App IDs")
                .accessibilityValue(result.plan.new_registrations_max.map { "Zero to \($0)" } ?? "Unknown")
            Text("Account capacity unknown. Local signing uses existing profiles.").font(.caption).foregroundStyle(.secondary)
            ForEach(result.plan.ids_requested, id: \.self) { Text($0).font(.callout.monospaced()) }
            Divider()
            ForEach(inv.extensions, id: \.path) { item in
                if policy == .strip {
                    Toggle("Remove " + item.title, isOn: Binding(get: { removed.contains(item.path) }, set: { chosen in
                        if chosen { removed.insert(item.path) } else { removed.remove(item.path) }
                    }))
                } else { LabeledContent(item.title, value: item.info.bundle_id ?? "Unknown ID") }
            }
            DisclosureGroup("\(inv.frameworks.count) \(inv.frameworks.count == 1 ? "framework" : "frameworks") · \(inv.libraries.count) \(inv.libraries.count == 1 ? "library" : "libraries")") {
                ForEach(inv.frameworks + inv.libraries, id: \.self) { Text($0).font(.caption) }
            }
            let warnings = result.plan.visibleWarnings(removing: removed)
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
            HStack {
                Text("Hourly background refresh").font(.headline)
                Spacer()
                if let scheduled = model.scheduled {
                    Button(scheduled ? "Disable" : "Enable") {
                        dismiss()
                        model.schedule(!scheduled)
                    }
                } else { Text("Status unavailable") }
            }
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
        }.frame(width: 480, height: 485).padding(24)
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
