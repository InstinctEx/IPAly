import Foundation

// Run with the isolated fake helper from transfer-smoke.sh.
@main
struct TransferSmoke {
    @MainActor private final class Events {
        var received = [String]()
        var asked = 0
    }

    @MainActor static func main() async throws {
        let cli = Bridge(executable: URL(fileURLWithPath: CommandLine.arguments[1]))
        for consent in [false, true] {
            let events = Events()
            do {
                let receipt: Receipt = try await cli.read([], confirmTransfer: {
                    events.asked += 1
                    return consent
                }, progress: { events.received.append($0) })
                precondition(consent && receipt.expires == 123)
                precondition(events.received.contains("Installing on iPhone · 52%"))
                precondition(!events.received.contains { $0.contains("fixture") })
            } catch {
                precondition(!consent && error.localizedDescription == "Cancelled before transfer.")
                precondition(events.received.isEmpty)
            }
            precondition(events.asked == 1)
        }
        print("Desktop transfer and cancellation smoke tests passed")
    }
}
