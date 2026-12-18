import SwiftUI

@main
struct VouyMobileApp: App {
    @StateObject private var store = VouyStore()

    var body: some Scene {
        WindowGroup {
            ContentView(store: store)
                .onOpenURL { url in
                    if let payload = store.applyQRPayload(url.absoluteString) {
                        Task {
                            _ = await store.saveAndConnect(
                                mode: payload.mode ?? .local,
                                url: payload.url,
                                tokenOrPasskey: payload.token
                            )
                        }
                    }
                }
        }
    }
}
