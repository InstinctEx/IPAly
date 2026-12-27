import SwiftUI

private struct AnisetteChoice: Identifiable {
    let name: String
    let url: String
    var id: String { url }
    static let presets = [
        AnisetteChoice(name: "StikStore (recommended)", url: "https://ani.stikstore.app"),
        AnisetteChoice(name: "Jkcoxson (Mac)", url: "https://mac-ani.jkcoxson.com"),
        AnisetteChoice(name: "SideStore (classic)", url: "https://ani.sidestore.io"),
        AnisetteChoice(name: "SideStore (.zip)", url: "https://ani.sidestore.zip"),
        AnisetteChoice(name: "SideStore (New, check first)", url: "https://new.ani.sidestore.io"),
        AnisetteChoice(name: "StikStore (Mac, check first)", url: "https://ani3.stikstore.app"),
        AnisetteChoice(name: "iLoader (check first)", url: "https://ani.iloader.app"),
        AnisetteChoice(name: "Local (private)", url: "local"),
        AnisetteChoice(name: "Custom HTTPS provider", url: "custom")
    ]
    static func name(for value: String) -> String {
        presets.first(where: { $0.url == value })?.name
            ?? URLComponents(string: value)?.host ?? "Custom provider"
    }
}

struct SignInSheet: View {
    @Environment(\.dismiss) private var dismiss
    @StateObject private var login = AccountLogin()
    @LocalState private var email = ""
    @LocalState private var password = ""
    @LocalState private var code = ""
    @LocalState private var confirmReset = false
    @LocalState private var selectedProvider: String
    @LocalState private var customProvider: String
    @FocusState private var focus: Field?
    enum Field { case email, password, code }
    let ready: (AccountEvent) -> Void

    init(initialProvider: String? = nil, ready: @escaping (AccountEvent) -> Void) {
        let initial = initialProvider ?? AnisetteChoice.presets[0].url
        let known = AnisetteChoice.presets.contains { $0.url == initial }
        _selectedProvider = State(initialValue: known ? initial : "custom")
        _customProvider = State(initialValue: known ? "" : initial)
        self.ready = ready
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Label(login.challenged ? "Verify your Apple Account" : "Sign in to your Apple Account",
                  systemImage: login.challenged ? "iphone" : "person.crop.circle")
                .font(.title2.bold())
            if login.challenged {
                Text(login.unknown ? "Choose how to receive a verification code." : login.sms ? "Enter the six-digit code from your text message." : "Enter the six-digit code shown on a trusted Apple device.")
                if !login.unknown {
                    SecureField("Verification code", text: $code)
                        .focused($focus, equals: .code).textContentType(.oneTimeCode)
                        .disabled(login.waiting)
                }
                Menu("Verification options") {
                    Button("Send to trusted devices") { submitMethod(["method": "devices"]) }
                    ForEach(login.numbers) { number in
                        Button("Text number ending in \(number.suffix)") { submitMethod(["method": "sms", "number": number.id]) }
                    }
                    if !login.unknown { Button("Resend code") { submitMethod(["method": "resend"]) } }
                }.disabled(login.waiting)
            } else {
                VStack(alignment: .leading, spacing: 8) {
                    Picker("Anisette provider", selection: $selectedProvider) {
                        ForEach(AnisetteChoice.presets) { choice in Text(choice.name).tag(choice.url) }
                    }.disabled(login.waiting)
                    if selectedProvider == "custom" {
                        TextField("https://provider.example", text: $customProvider)
                            .disabled(login.waiting).textContentType(.URL)
                    }
                    if provider == "local" {
                        Text("Authentication data stays on this Mac. The first use downloads an Apple installer archive (about 280 MB).")
                    } else {
                        Text("The selected third-party provider receives your IP address and virtual device-authentication data, including during renewal. Your password, verification codes and developer tokens are sent only to Apple.")
                    }
                    Text("This uses unofficial Apple authentication. Your session is saved in Keychain.")
                }.font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                VStack(spacing: 10) {
                    TextField("Apple Account email", text: $email)
                        .focused($focus, equals: .email).textContentType(.username)
                    SecureField("Password", text: $password)
                        .focused($focus, equals: .password).textContentType(.password)
                }.disabled(login.waiting)
                Menu("Authentication options") {
                    Button("Check selected provider") {
                        password = ""
                        login.checkAuthentication(reset: false, provider: provider)
                    }
                    Button("Reset provider authentication…") { confirmReset = true }
                }.disabled(login.waiting || !validProvider)
                if !login.authenticationNotice.isEmpty {
                    Label(login.authenticationNotice, systemImage: "checkmark.circle")
                        .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
            if !login.problem.isEmpty {
                Label(login.problem, systemImage: "exclamationmark.triangle")
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                if login.waiting { ProgressView().controlSize(.small); Text("Checking with Apple…") }
                Spacer()
                Button("Cancel") { login.stop(); dismiss() }.keyboardShortcut(.cancelAction)
                Button(login.challenged ? "Verify" : "Sign in") {
                    let payload = login.challenged ? ["code": code] : ["email": address, "password": password]
                    password = ""
                    code = ""
                    login.submit(payload, provider: provider) { event in ready(event); dismiss() }
                }.keyboardShortcut(.defaultAction).disabled(!valid || !validProvider || login.waiting || login.unknown)
            }
        }
        .textFieldStyle(.roundedBorder).controlSize(.large).padding(26).frame(width: 455)
        .onAppear { focus = .email }
        .onChange(of: provider) {
            password = ""
            login.authenticationNotice = ""
            login.problem = ""
        }
        .onChange(of: login.challenged) { focus = login.challenged ? .code : .password }
        .onChange(of: login.waiting) {
            if !login.waiting && login.challenged && !login.unknown { focus = .code }
        }
        .onDisappear { password = ""; code = ""; login.stop() }
        .confirmationDialog("Reset selected provider authentication?", isPresented: $confirmReset, titleVisibility: .visible) {
            Button("Reset and check") {
                password = ""
                login.checkAuthentication(reset: true, provider: provider)
            }
            Button("Cancel", role: .cancel) { }
        } message: {
            Text("IPAly will replace its own virtual authentication state for this provider in Keychain and check it with Apple. This requires a new sign-in. No password is used for the check.")
        }
    }

    private func submitMethod(_ payload: [String: String]) {
        code = ""
        login.submit(payload) { event in ready(event); dismiss() }
    }
    private var provider: String {
        selectedProvider == "custom" ? customProvider.trimmingCharacters(in: .whitespacesAndNewlines) : selectedProvider
    }
    private var validProvider: Bool {
        if provider == "local" { return true }
        guard provider.count <= 512, let parts = URLComponents(string: provider) else { return false }
        return parts.scheme?.lowercased() == "https" && parts.host != nil && parts.user == nil
            && parts.password == nil && parts.query == nil && parts.fragment == nil
    }
    private var address: String { email.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var valid: Bool {
        login.challenged ? code.count == 6 && code.utf8.allSatisfy { (48...57).contains($0) }
            : !address.isEmpty && !password.isEmpty
    }
}

struct AccountPanel: View {
    @ObservedObject var model: Workbench
    @Binding var signIn: Bool
    @LocalState private var signOut = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let email = model.account?.email {
                HStack {
                    Text(email).lineLimit(1).truncationMode(.middle)
                    Spacer()
                    Button("Sign out…") { signOut = true }
                }
                if let provider = model.account?.provider {
                    LabeledContent("Anisette", value: AnisetteChoice.name(for: provider)).font(.callout)
                }
                if model.account?.expired == true {
                    Label("Session expired. Sign in again to prepare or renew profiles.", systemImage: "exclamationmark.triangle").font(.callout)
                }
                Button("Sign in again…") { signIn = true }
                Picker("Team", selection: $model.teamID) {
                    Text("Choose team").tag("")
                    ForEach(model.account?.teams ?? []) { team in
                        Text("\(team.name) · \(team.id)").tag(team.id)
                    }
                }
                if model.managed {
                    Label("Profiles ready", systemImage: "checkmark.circle.fill")
                        .foregroundStyle(.green)
                }
            } else {
                if model.accountLocked {
                    Button("Unlock saved account…") { model.unlockAccount() }
                } else {
                    Button("Sign in to Apple Account…") { signIn = true }
                }
                Text("Prepare development profiles for the selected destination without Xcode.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        .alert("Sign out on this Mac?", isPresented: $signOut) {
            Button("Sign out", role: .destructive) { model.logout() }
            Button("Cancel", role: .cancel) {}
        } message: { Text("Automatic profile renewal needs a signed-in account. Installed apps stay on your device.") }
    }
}

struct RegistrationSheet: View {
    @ObservedObject var model: Workbench
    let request: ProvisionRequest
    @LocalState private var allowLoginReset = false
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            let updating = request.plan.installed_build != nil
            let title = model.inventory?.inventory.app.title ?? "app"
            Text(updating ? "Update \(title)?" : request.plan.changesAccount ? "Review Apple Account changes" : "Review \(title)").font(.title2.bold()).lineLimit(2)
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    LabeledContent("Account", value: model.account?.email ?? "")
                    LabeledContent("Team", value: request.teamID)
                    LabeledContent("Device", value: model.destinationLabel)
                    if request.plan.other_copy {
                        Label("Separate installation", systemImage: "exclamationmark.triangle").foregroundStyle(.orange)
                        Text("The installed copy uses a team suffix. The original bundle ID cannot update it or access its private logins. Cancel and choose Match installed team suffix in Settings to update that copy.").fixedSize(horizontal: false, vertical: true)
                    }
                    if let build = request.plan.installed_build {
                        LabeledContent("Installed build", value: build)
                        LabeledContent("Selected build", value: model.inventory?.inventory.app.info.build ?? "Unknown")
                        Text("IPAly updates in place and checks login storage before signing. The app can still expire sessions.").fixedSize(horizontal: false, vertical: true)
                        if request.plan.storage_warning {
                            Text("This app uses shared storage. If your profile can’t preserve it, the update will stop.").foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                            Toggle("Allow this update even if it may sign me out", isOn: $allowLoginReset)
                        }
                    }
                    if request.plan.personal {
                        Label("Team signing", systemImage: "signature").font(.headline)
                        Text("IPAly keeps authorized App Groups and matches shared Keychain requests across the app and its extensions. Features that require the publisher’s permissions may be unavailable.")
                            .foregroundStyle(.secondary)
                    }
                    if model.sharesProfile {
                        Text("One profile covers the signing request. iOS may reject the install or disable extensions. IPAly won’t register extra IDs automatically.").foregroundStyle(.secondary)
                    }
                    LabeledContent("Extensions kept", value: "\(model.kept.count) of \(model.extensions.count)")
                    ForEach(model.extensions.filter { model.removed.contains($0.path) }, id: \.path) { Text("Remove \($0.title)") }
                    if !request.plan.library_actions.isEmpty {
                        Text("Custom libraries").font(.headline)
                        ForEach(request.plan.library_actions, id: \.self) { action in
                            Text(action).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    Divider()
                    LabeledContent("New App IDs", value: String(request.plan.new_ids.count)).font(.headline)
                    LabeledContent("Available registrations", value: request.plan.available.flatMap { $0 >= 0 ? String($0) : nil } ?? "Unknown")
                    if request.plan.insufficientCapacity {
                        Label("Too few registrations. Review your extension policy or wait for registrations to become available.", systemImage: "exclamationmark.triangle")
                    }
                    ForEach(request.plan.ids, id: \.self) { identifier in
                        LabeledContent(request.plan.new_ids.contains(identifier) ? "Register" : "Reuse", value: identifier)
                    }
                    LabeledContent("Apple device list", value: request.plan.register_device ? "Registration required" : "Already registered")
                    if request.plan.register_device {
                        Text("Apple didn’t list this device for the selected team. Approval registers it with Apple.").foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    LabeledContent("Create certificate", value: request.plan.create_certificate ? "Yes" : "No")
                    if request.plan.changesAccount { Text("Account changes remain even if signing fails.").foregroundStyle(.secondary) }
                }.textSelection(.enabled)
            }
            HStack {
                Spacer()
                if model.busy {
                    ProgressView().controlSize(.small)
                    Text(model.activity)
                } else {
                    Button("Cancel") { model.registration = nil }.keyboardShortcut(.cancelAction)
                    Button(updating ? (request.plan.changesAccount ? "Approve & Update" : "Update") : request.action == .export ? "Approve & Export…" : "Approve & Install") { model.approve(request, allowLoginReset: allowLoginReset) }
                        .buttonStyle(.borderedProminent).disabled(request.plan.insufficientCapacity)
                }
            }
        }.frame(width: 460, height: 450).padding(26)
    }
}
