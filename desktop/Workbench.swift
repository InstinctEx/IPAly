import SwiftUI

typealias LocalState<Value> = SwiftUI.State<Value>

@main
struct IPAly: App {
    var body: some Scene {
        Window("IPAly", id: "install") {
            Workspace()
        }
        .defaultSize(width: 520, height: 565)
        .windowResizability(.contentSize)
    }
}

struct Workspace: View {
    @StateObject var model = Workbench()
    @LocalState private var targeted = false
    @LocalState private var showLibrary = false
    @LocalState private var showSettings = false
    @LocalState private var showInfo = false
    @LocalState private var showExtensions = false
    @LocalState private var resumeLogin = false
    @LocalState private var loginSucceeded = false

    var body: some View {
        VStack(spacing: 16) {
            dropTarget
            VStack(spacing: 0) {
                row("Destination", model.useMac ? "macbook" : "iphone") { destination }
                Divider().padding(.leading, 32)
                row("Signing", "person.crop.circle") { account }
                if !model.extensions.isEmpty {
                    Divider().padding(.leading, 32)
                    row("Extensions", "puzzlepiece.extension") { extensionActions }
                }
            }
            .padding(.horizontal, 16).padding(.vertical, 4)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 19))
            .disabled(model.busy)
            bottom
        }
        .padding(.horizontal, 24).padding(.bottom, 22).padding(.top, 12)
        .frame(minWidth: 470, maxWidth: 640, minHeight: 535, maxHeight: 760)
        .background {
            ZStack {
                Color(nsColor: .windowBackgroundColor)
                RadialGradient(colors: [.indigo.opacity(0.18), .clear], center: .topLeading, startRadius: 0, endRadius: 460)
                RadialGradient(colors: [.cyan.opacity(0.13), .clear], center: .topTrailing, startRadius: 0, endRadius: 405)
            }.ignoresSafeArea()
        }
        .dropDestination(for: URL.self) { urls, _ in
            guard urls.count == 1, model.canOpen else { return false }
            model.open(urls[0])
            return true
        } isTargeted: { targeted = $0 }
        .toolbar {
            Button { showLibrary = true } label: { Label("Saved apps", systemImage: "clock.arrow.circlepath") }
                .help("Saved apps and refresh").disabled(model.busy)
            Button { showSettings = true } label: { Label("Settings", systemImage: "slider.horizontal.3") }
                .keyboardShortcut(",").help("Signing, libraries and refresh").disabled(model.busy)
        }
        .onAppear { model.scan(initial: true) }
        .observeUSB(model, canSwitch: !showSettings && !showExtensions && !showLibrary && !showInfo)
        .onOpenURL { model.open($0) }
        .sheet(item: $model.registration) { RegistrationSheet(model: model, request: $0) }
        .sheet(isPresented: $model.requestLogin, onDismiss: {
            defer { resumeLogin = false; loginSucceeded = false }
            if resumeLogin && loginSucceeded { model.begin() }
        }) {
            SignInSheet(initialProvider: model.account?.provider) {
                model.setAccount($0, newLogin: true)
                loginSucceeded = true
            }
        }
        .sheet(isPresented: $showLibrary) { LibrarySheet(model: model) }
        .sheet(isPresented: $showSettings) { SigningSettings(model: model) }
        .sheet(isPresented: $showExtensions) { ExtensionSelection(model: model) }
        .sheet(isPresented: $showInfo) {
            if let result = model.inventory {
                VStack(alignment: .trailing) {
                    ScrollView { InventoryCard(result: result, useAccount: model.useAccount, removed: model.removed) }
                    Button("Done") { showInfo = false }.keyboardShortcut(.defaultAction)
                }.padding().frame(width: 470, height: 430)
            }
        }
    }

    private func row<Content: View>(_ title: String, _ symbol: String, @ViewBuilder content: () -> Content) -> some View {
        HStack(spacing: 10) {
            Image(systemName: symbol).font(.system(size: 17)).frame(width: 22).foregroundStyle(.secondary)
            Text(title).fontWeight(.medium)
            Spacer(minLength: 4)
            content()
        }.frame(minHeight: 46)
    }

    private var dropTarget: some View {
        VStack(spacing: 10) {
            Image(systemName: model.inventory == nil ? "shippingbox.fill" : "doc.text.magnifyingglass")
                .font(.system(size: 34, weight: .medium))
                .foregroundStyle(.white)
                .frame(width: 68, height: 68)
                .background(LinearGradient(colors: [.init(red: 0.47, green: 0.54, blue: 1), .indigo], startPoint: .topLeading, endPoint: .bottomTrailing), in: RoundedRectangle(cornerRadius: 18))
                .shadow(color: .indigo.opacity(0.22), radius: 8, y: 5)
                .accessibilityHidden(true)
            if let app = model.inventory?.inventory.app {
                HStack(spacing: 6) {
                    Text(app.title).font(.title2.bold()).lineLimit(1).help(app.title).accessibilityLabel("Inspected " + app.title)
                    Button { showInfo = true } label: { Label("App details", systemImage: "info.circle") }
                        .buttonStyle(.plain).labelStyle(.iconOnly).foregroundStyle(.secondary)
                }
                Text([app.info.version, app.info.bundle_id].compactMap { $0 }.joined(separator: "  ·  "))
                    .font(.callout).foregroundStyle(.primary).lineLimit(1).truncationMode(.middle).help(app.info.bundle_id ?? "")
            } else {
                Text("Drop an IPA here").font(.title2.bold())
            }
            Button(model.inventory == nil ? "Choose IPA…" : "Change IPA…") {
                if let url = model.choose("ipa", title: "Choose an iOS app").first { model.open(url) }
            }.controlSize(.large).keyboardShortcut("o")
        }
        .padding(14).frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(.indigo.opacity(targeted ? 0.14 : 0.025), in: RoundedRectangle(cornerRadius: 24))
        .overlay {
            if targeted || model.inventory == nil {
                RoundedRectangle(cornerRadius: 24).strokeBorder(.indigo.opacity(targeted ? 1 : 0.42), style: StrokeStyle(lineWidth: targeted ? 2 : 1.3, dash: [6, 5]))
            }
        }.disabled(!model.canOpen)
    }

    private var destination: some View {
        Menu {
            if model.macAvailable {
                Button("This Mac", systemImage: "macbook") { model.destinationChosen = true; model.useMac = true }
            }
            if model.devices.isEmpty {
                Button("iPhone via USB", systemImage: "iphone") { model.destinationChosen = true; model.useMac = false }
            }
            ForEach(model.devices) { device in
                Button(device.label, systemImage: "iphone") {
                    model.destinationChosen = true
                    model.useMac = false
                    model.deviceID = device.id
                }
            }
        } label: {
            Text(model.useMac ? "This Mac" : model.device?.name ?? (model.devices.isEmpty ? "Connect iPhone" : "Choose iPhone"))
                .lineLimit(1).truncationMode(.middle)
        }.fixedSize(horizontal: false, vertical: true).frame(maxWidth: 200, alignment: .trailing)
        .accessibilityLabel("Destination").accessibilityValue(model.destinationLabel).help(model.destinationLabel)
    }

    @ViewBuilder private var account: some View {
        if !model.useAccount {
            Button("Local profiles…") { showSettings = true }
        } else if model.providerChanged {
            Button("Review provider…") { showSettings = true }
        } else if model.needsSignIn {
            Button(model.accountLocked ? "Unlock account…" : "Sign in…") {
                resumeLogin = false
                if model.accountLocked { model.unlockAccount() } else { model.requestLogin = true }
            }.buttonStyle(.link)
        } else if (model.account?.teams?.count ?? 0) > 1 {
            Picker("Team", selection: $model.teamID) {
                Text("Choose team").tag("")
                ForEach(model.account?.teams ?? []) { Text($0.name).tag($0.id) }
            }.labelsHidden().frame(maxWidth: 200)
        } else {
            Button { showSettings = true } label: {
                Label { Text("Signed in").foregroundStyle(.primary) } icon: { Image(systemName: "checkmark.circle.fill").foregroundStyle(.green) }
            }.buttonStyle(.plain).help("Account settings")
        }
    }

    private var extensionActions: some View {
        Button {
            showExtensions = true
        } label: {
            let count = model.kept.count
            let cost = model.inventory?.plan.new_registrations_max.map { "\($0) App \($0 == 1 ? "ID" : "IDs")" } ?? "IDs unknown"
            Text(model.requiresExtensionDecision ? "Choose…" : "\(count) kept · \(model.useAccount ? cost : "Local profiles")…")
        }
    }

    @ViewBuilder private var bottom: some View {
        VStack(spacing: 10) {
            if model.busy {
                HStack {
                    ProgressView().controlSize(.small)
                    Text(model.activity).lineLimit(2)
                    if model.canCancel { Button("Cancel") { model.cancel() }.keyboardShortcut(.cancelAction) }
                }.frame(minHeight: 46)
            } else {
                if !model.problem.isEmpty || !model.message.isEmpty {
                    ScrollView {
                        VStack(spacing: 4) {
                            if !model.message.isEmpty { Text(model.message) }
                            if !model.problem.isEmpty {
                                Label { Text(model.problem) } icon: { Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange) }
                            }
                        }.foregroundStyle(.primary).textSelection(.enabled).frame(maxWidth: .infinity)
                    }.frame(height: model.problem.isEmpty || model.message.isEmpty ? 48 : 92)
                } else if !model.actionHint.isEmpty {
                    Text(model.actionHint).font(.callout).foregroundStyle(.primary).lineLimit(2)
                }
                HStack(spacing: 12) {
                    if let url = model.installedApp {
                        Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([url]) }
                    } else if let url = model.exportedIPA {
                        Button("Show export") { NSWorkspace.shared.activateFileViewerSelecting([url]) }
                    } else if model.primaryAction != .export && (model.configured || model.readyForRegistration) {
                        Button("Export IPA…") { model.start(.export) }
                            .disabled(model.exportBlocked || !model.selectionValid)
                            .help(model.exportBlocked ? "Turn off Match installed team suffix to export." : "Choose the destination for a signed archive.")
                    }
                    if #available(macOS 26, *) {
                        startButton.buttonStyle(.glassProminent)
                    } else {
                        startButton.buttonStyle(.borderedProminent)
                    }
                }.controlSize(.large)
            }
        }.frame(maxWidth: .infinity, minHeight: 65).multilineTextAlignment(.center)
    }

    private var startButton: some View {
        Button {
            resumeLogin = model.needsSignIn
            model.begin()
        } label: {
            Text(model.primaryAction == .export ? "Export IPA…" : "Start")
                .font(.headline).frame(maxWidth: .infinity, minHeight: 26)
        }.tint(Color(red: 0.26, green: 0.21, blue: 0.72)).keyboardShortcut(.defaultAction).disabled(!model.canStart)
    }
}
