import SwiftUI
import IOKit

// IOKit requires draining every iterator, including the initial registration.
// No serial numbers or USB descriptor strings leave the callback.
private let usbChanged = Notification.Name("IPAlyUSBChanged")
private func drainUSB(_ iterator: io_iterator_t) -> Bool {
    var apple = false
    while true {
        let device = IOIteratorNext(iterator)
        if device == IO_OBJECT_NULL { break }
        let vendor = IORegistryEntryCreateCFProperty(device, "idVendor" as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue() as? NSNumber
        if vendor?.intValue == 0x05ac { apple = true }
        IOObjectRelease(device)
    }
    return apple
}

private final class USBEvents: ObservableObject {
    private let port: IONotificationPortRef?
    private var iterators = [io_iterator_t]()
    var available: Bool { iterators.count == 2 }
    init() {
        port = IONotificationPortCreate(kIOMainPortDefault)
        guard let port else { return }
        IONotificationPortSetDispatchQueue(port, .main)
        for event in [kIOFirstMatchNotification, kIOTerminatedNotification] {
            var iterator: io_iterator_t = IO_OBJECT_NULL
            guard let matching = IOServiceMatching("IOUSBHostDevice") else { continue }
            let callback: IOServiceMatchingCallback
            if event == kIOFirstMatchNotification {
                callback = { _, iterator in
                    let apple = drainUSB(iterator)
                    NotificationCenter.default.post(name: usbChanged, object: apple)
                }
            } else {
                callback = { _, iterator in
                    _ = drainUSB(iterator)
                    NotificationCenter.default.post(name: usbChanged, object: false)
                }
            }
            if IOServiceAddMatchingNotification(port, event, matching, callback, nil, &iterator) == KERN_SUCCESS {
                iterators.append(iterator)
                _ = drainUSB(iterator)
            }
        }
    }
    deinit {
        for iterator in iterators { IOObjectRelease(iterator) }
        if let port { IONotificationPortDestroy(port) }
    }
}

private struct ObserveUSB: ViewModifier {
    @ObservedObject var model: Workbench
    let canSwitch: Bool
    @Environment(\.scenePhase) private var phase
    @StateObject private var observer = USBEvents()
    @LocalState private var change = 0
    @LocalState private var reconnect = 0
    private var active: Bool {
        canSwitch && phase == .active && !model.busy && model.registration == nil && !model.requestLogin
    }
    func body(content: Content) -> some View {
        content
            .onReceive(NotificationCenter.default.publisher(for: usbChanged)) { note in
                change &+= 1
                if note.object as? Bool == true { reconnect &+= 1 }
            }
            .onReceive(NSWorkspace.shared.notificationCenter.publisher(for: NSWorkspace.didWakeNotification)) { _ in
                change &+= 1
                reconnect &+= 1
            }
            .task(id: active ? change : -1) {
                guard active else { return }
                // Give usbmuxd time to register a newly attached phone.
                repeat {
                    do { try await Task.sleep(for: .milliseconds(750)) } catch { return }
                    await model.observeDevices()
                    if observer.available { break }
                    do { try await Task.sleep(for: .seconds(15)) } catch { return }
                } while !Task.isCancelled
            }
            .task(id: reconnect) {
                guard reconnect > 0, model.scheduled == true else { return }
                do { try await Task.sleep(for: .seconds(4)) } catch { return }
                guard !model.busy, model.registration == nil, !model.requestLogin else { return }
                // The CLI rechecks the LaunchAgent and never bootstraps a disabled job.
                _ = try? await Bridge().run(["schedule", "retry"])
            }
    }
}

extension View {
    func observeUSB(_ model: Workbench, canSwitch: Bool) -> some View {
        modifier(ObserveUSB(model: model, canSwitch: canSwitch))
    }
}

struct InstalledAppsButton: View {
    @ObservedObject var model: Workbench
    @LocalState private var showing = false
    @LocalState private var apps: [DevelopmentApp]?
    @LocalState private var problem = ""
    var body: some View {
        Button("Installed development apps…") { showing = true }
            .disabled(model.device == nil)
            .sheet(isPresented: $showing) {
                VStack(alignment: .leading, spacing: 12) {
                    Text("Installed development apps").font(.title2.bold())
                    if let apps {
                        Text("\(apps.count) recognized on this iPhone. The count includes all teams. iOS determines available slots.")
                            .foregroundStyle(.secondary)
                        List(apps) { app in
                            VStack(alignment: .leading, spacing: 4) {
                                Text(app.bundle_id).font(.headline).textSelection(.enabled)
                                Text("\(app.signer) · Build \(app.build ?? "unknown")")
                                    .font(.caption).foregroundStyle(.secondary)
                            }.padding(.vertical, 4)
                        }
                    } else if !problem.isEmpty {
                        Text(problem).foregroundStyle(.primary)
                    } else {
                        ProgressView("Reading the paired iPhone…")
                    }
                    Spacer()
                    HStack { Spacer(); Button("Done") { showing = false }.keyboardShortcut(.cancelAction) }
                }.frame(width: 440, height: 350).padding(24)
                .task(id: model.deviceID) {
                    apps = nil
                    problem = ""
                    do {
                        let found: [DevelopmentApp] = try await Bridge().read(["installed-apps", model.deviceID])
                        if !Task.isCancelled { apps = found }
                    } catch { if !Task.isCancelled { problem = error.localizedDescription } }
                }
            }
    }
}

struct ScheduledStatus: View {
    @ObservedObject var model: Workbench
    @LocalState private var status: Schedule?
    @LocalState private var updating = false
    @LocalState private var problem = ""
    private func load(_ action: String) async {
        guard !updating else { return }
        updating = true
        defer { updating = false }
        do {
            let response: Schedule = try await Bridge().read(["schedule", action])
            status = response
            model.scheduled = response.enabled
            problem = ""
        } catch { problem = error.localizedDescription }
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("Hourly background refresh").font(.headline)
                Spacer()
                if let status {
                    if status.needs_repair == true {
                        Button("Repair") { Task { await load("repair") } }
                    }
                    let started = status.enabled || status.needs_repair == true
                    Button(started ? "Disable" : "Enable") {
                        Task { await load(started ? "disable" : "enable") }
                    }
                } else if !updating {
                    Button("Check again") { Task { await load("status") } }
                }
                if updating { ProgressView().controlSize(.small) }
            }.disabled(updating)
            if status?.needs_repair == true {
                Text("The background helper moved or stopped. Repair to use this copy of IPAly.")
                    .foregroundStyle(.primary).font(.caption)
            }
            if let last = status?.last {
                Text("Last check \(Date(timeIntervalSince1970: last.checked_at).formatted()) · \(last.outcome)")
                    .foregroundStyle(last.failed == 0 ? Color.secondary : .primary).font(.caption)
                if last.failed > 0 {
                    Text("Review the device connection, profile expiry and sign-in before retrying.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
            if !problem.isEmpty { Text(problem).foregroundStyle(.primary).font(.caption) }
        }.task { await load("status") }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            Task { await load("status") }
        }
    }
}
