# Vouy Mobile (iOS / SwiftUI)

Native SwiftUI companion for Vouy Desktop. Connects to the desktop Vouy remote server over **Local Network**, **Tunnel**, or **Hosted Instance**, with **AVFoundation QR Code Sign-In** (`vouy://pair?url=...&token=...` or JSON) persisted in iOS Keychain.

## Structure

- `VouyMobile/VouyMobileApp.swift` — App entry point + `vouy://` deep-link pairing handler
- `VouyMobile/Theme.swift` — Minimal Vouy presets (`Paper`, `Graphite`, `Midnight`, `Sky`, `Sage`, `Linen`) and soft animated sky wash
- `VouyMobile/Models.swift` — Navigation tabs (`Home`, `Crew`, `More`), connection modes, QR payload parser, chat & project models
- `VouyMobile/ServerClient.swift` — Keychain persistence + `URLSession` client for `/health`, `/auth/login`, `/api/status`, `/api/projects`, `/api/task`, `/api/tides/trigger`
- `VouyMobile/ContentView.swift` — Floating bottom tab bar + slide-out Chats drawer container
- `VouyMobile/HomeView.swift` — Menu/Voice pills, animated wash, greeting + suggestion card, pill composer (`+`, `Ask anything`, mic)
- `VouyMobile/DrawerView.swift` — `Home` / `Crew` / `More` links, scrollable `Chats`, `New` + search & settings pills
- `VouyMobile/MoreView.swift` — 2-column borderless tiles (`Projects`, `Crew`, `Scheduled`, `Extensions`, `Voice`, `Customize`, `Connect`, `Settings`) + bottom search pill
- `VouyMobile/CrewView.swift` — Crew team room + `Message Crew` pill composer
- `VouyMobile/PairingView.swift` — Local / Tunnel / Hosted connection setup + QR launch
- `VouyMobile/QRScannerView.swift` — `AVFoundation` QR camera scanner + paste fallback

## Run in Xcode

1. Create a new iOS App target in Xcode (SwiftUI, iOS 17+) and add the Swift files in `VouyMobile/` plus `Info.plist` (`NSCameraUsageDescription` and `vouy://` URL scheme), **or** open `VouyMobile/Package.swift` and link the `VouyMobile` library target in an iOS app wrapper.
2. Build and run on iPhone or Simulator.
