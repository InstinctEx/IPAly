import SwiftUI

@main
struct Inspector: App {
    var body: some Scene {
        Window("IPAly", id: "workspace") {
            Workspace()
        }
        .defaultSize(width: 975, height: 715)
    }
}

struct Workspace: View {
    @StateObject var model = Workbench()
    @LocalState private var targeted = false
    @LocalState private var showLibrary = false
    @LocalState private var confirmPair = false
    @LocalState private var signIn = false
    @LocalState private var advanced = false

    var body: some View {
        VStack(spacing: 0) {
            HStack(alignment: .top, spacing: 0) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 18) {
                        dropTarget
                        if let inspected = model.inventory {
                            InventoryCard(result: inspected, policy: model.policy, removed: $model.removed)
                        } else {
                            Label("Inspection stays on this Mac. Your original IPA is never overwritten.", systemImage: "lock")
                                .font(.callout).foregroundStyle(.secondary)
                        }
                    }.frame(maxWidth: .infinity, alignment: .leading).padding(24)
                }
                Divider()
                ScrollView {
                    settings.padding(22)
                }.frame(width: 352).background(.background)
            }
            .disabled(model.busy)
            Divider()
            footer
        }
        .frame(minWidth: 820, minHeight: 575)
        .tint(.indigo)
        .toolbar {
            Button { model.scan() } label: { Label("Scan devices", systemImage: "arrow.clockwise") }
                .help("Scan USB devices and signing identities (⌘R)")
                .keyboardShortcut("r").disabled(model.busy)
            Button { showLibrary = true } label: { Label("Saved apps", systemImage: "clock.arrow.circlepath") }
                .help("Manage saved refresh recipes").disabled(model.busy)
        }
        .onAppear { model.scan(initial: true) }
        .onOpenURL { model.open($0) }
        .sheet(item: $model.registration) { request in
            RegistrationSheet(model: model, request: request)
        }
        .sheet(isPresented: $signIn) {
            SignInSheet(initialProvider: model.account?.provider) { model.setAccount($0, newLogin: true) }
        }
        .sheet(isPresented: $showLibrary) { LibrarySheet(model: model) }
        .alert("Pair this iPhone?", isPresented: $confirmPair) {
            Button("Pair") { model.pair() }
            Button("Cancel", role: .cancel) {}
        } message: { Text("Unlock \(model.device?.label ?? "the device") and approve Trust to allow this Mac to communicate with it.") }
    }

    var dropTarget: some View {
        VStack(spacing: 12) {
            Image(systemName: model.inventory == nil ? "shippingbox.fill" : "checkmark.seal.fill")
                .font(.system(size: 44, weight: .medium))
                .foregroundStyle(.indigo.gradient)
                .padding(14).background(.indigo.opacity(0.10), in: Circle())
                .accessibilityHidden(true)
            Text(model.file?.lastPathComponent ?? "Drop an IPA here")
                .font(.system(size: 21, weight: .semibold)).lineLimit(2).truncationMode(.middle)
            if model.file == nil {
                Text("Choose an app to sideload on your Mac or iPhone.")
                    .multilineTextAlignment(.center).foregroundStyle(.secondary)
            }
            Button(model.file == nil ? "Choose IPA…" : "Change IPA…") {
                if let url = model.choose("ipa", title: "Choose an iOS app").first { model.open(url) }
            }.controlSize(.large).keyboardShortcut("o")
        }
        .frame(maxWidth: .infinity, minHeight: model.file == nil ? 322 : 185)
        .padding(12)
        .background(.indigo.opacity(targeted ? 0.16 : 0.035), in: RoundedRectangle(cornerRadius: 18))
        .overlay(RoundedRectangle(cornerRadius: 18).strokeBorder(.indigo.opacity(targeted ? 1 : 0.45), style: StrokeStyle(lineWidth: 1.5, dash: [6, 5])))
        .dropDestination(for: URL.self) { urls, _ in
            guard urls.count == 1, let url = urls.first, !model.busy else { return false }
            model.open(url)
            return true
        } isTargeted: { targeted = $0 }
    }

    var settings: some View {
        VStack(alignment: .leading, spacing: 14) {
            Label("Destination", systemImage: model.useMac ? "macbook" : "iphone").font(.headline)
            if model.macAvailable {
                Picker("Destination", selection: $model.useMac) {
                    Text("iPhone").tag(false)
                    Text("This Mac").tag(true)
                }.pickerStyle(.segmented).labelsHidden()
            }
            if model.useMac {
                Toggle("Open after install", isOn: $model.openAfterInstall)
                Text("Installs in /Applications/iOS.")
                    .foregroundStyle(.secondary)
            } else if model.devices.isEmpty {
                Text("Connect and unlock an iPhone, then press ⌘R. You can export with local profiles while disconnected.")
                    .foregroundStyle(.secondary)
            } else {
                HStack {
                    Picker("Device", selection: $model.deviceID) {
                        Text("Select device").tag("")
                        ForEach(model.devices) { Text($0.label).tag($0.id) }
                    }.labelsHidden()
                    Button("Pair…") { confirmPair = true }.disabled(model.device == nil)
                }
            }
            Divider()
            Label("Signing", systemImage: "signature").font(.headline)
            if model.inventory?.inventory.extensions.isEmpty == false {
                Picker("Extensions", selection: $model.policy) {
                    ForEach(Policy.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                }.onChange(of: model.policy) { if !model.busy { model.inspect() } }
            }
            Picker("Signing source", selection: $model.useAccount) {
                Text("Apple Account").tag(true)
                Text("Local profiles").tag(false)
            }.pickerStyle(.segmented).labelsHidden()
            if model.useAccount {
                AccountPanel(model: model, signIn: $signIn)
            } else {
                Picker("Identity", selection: $model.identity) {
                    Text("Choose Keychain identity").tag("")
                    ForEach(model.identities, id: \.self) { Text("Apple Development · …\($0.suffix(8))").tag($0) }
                }
                if model.identities.isEmpty {
                    Text("Add a development identity to Keychain and press ⌘R, or choose Apple Account.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                Inputs(title: "Profiles", ext: "mobileprovision", urls: $model.profiles, model: model)
                Text("Add the main profile first, then any extension profiles.").font(.caption).foregroundStyle(.secondary)
            }
            Divider()
            DisclosureGroup("Advanced options", isExpanded: $advanced) {
                VStack(alignment: .leading, spacing: 10) {
                    Inputs(title: "Custom libraries", ext: "dylib", urls: $model.libraries, model: model)
                    Text("Use trusted iOS libraries referenced by the app.").font(.caption).foregroundStyle(.secondary)
                    if !model.useMac {
                        Toggle("Save inputs for refresh", isOn: $model.remember)
                        if model.remember {
                            Toggle("Allow paired Wi-Fi for refresh", isOn: $model.wifiRefresh)
                            if model.useAccount {
                                Toggle("Renew profiles with Apple", isOn: $model.renew)
                            }
                        }
                    }
                }.padding(.top, 8)
            }

        }
    }

    var footer: some View {
        HStack(spacing: 12) {
            if model.busy {
                ProgressView().controlSize(.small).accessibilityLabel(model.activity)
                Text(model.activity)
                if model.canCancel { Button("Cancel") { model.cancel() }.keyboardShortcut(.cancelAction) }
            } else if !model.problem.isEmpty || !model.message.isEmpty {
                ScrollView {
                    VStack(alignment: .leading) {
                        if !model.message.isEmpty { Text(model.message) }
                        if !model.problem.isEmpty { Label(model.problem, systemImage: "exclamationmark.triangle").foregroundStyle(.orange) }
                    }.frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
                }.frame(height: 52)
            } else {
                Label(model.actionHint, systemImage: "info.circle").foregroundStyle(.secondary)
            }
            Spacer()
            if !model.busy {
                if let url = model.installedApp {
                    Button("Open App") {
                        if !NSWorkspace.shared.open(url) {
                            model.problem = "Couldn’t open the installed app. Check its profile and compatibility."
                            NSWorkspace.shared.activateFileViewerSelecting([url])
                        }
                    }
                } else if let url = model.exportedIPA {
                    Button("Show export") { NSWorkspace.shared.activateFileViewerSelecting([url]) }
                }
                if model.exportedIPA == nil && (model.configured || model.readyForRegistration) && model.primaryAction != .export {
                    Button("Export IPA…") { model.start(.export) }
                }
                if model.inventory != nil && model.needsSignIn {
                    Button(model.accountLocked ? "Unlock account…" : "Sign in…") {
                        if model.accountLocked { model.unlockAccount() } else { signIn = true }
                    }.buttonStyle(.borderedProminent)
                } else if model.inventory != nil {
                    Button(model.primaryAction == .export ? "Export IPA…" : "Sideload") {
                        model.start(model.primaryAction)
                    }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.return, modifiers: .command)
                    .disabled(!(model.configured || model.readyForRegistration))
                }
            }
        }.padding(.horizontal, 22).frame(minHeight: 74).controlSize(.large)
    }
}

typealias LocalState<Value> = SwiftUI.State<Value>
