# Vouy Mobile (Android / Jetpack Compose)

Native Kotlin + Jetpack Compose starter for Vouy Desktop. Connects directly to the desktop Vouy remote server over **Local Network**, **Tunnel**, or **Hosted Instance**, and supports `vouy://pair?url=...&token=...` QR/deep-link sign-in stored in `SharedPreferences`.

## Structure

- `settings.gradle.kts`, `build.gradle.kts`, `app/build.gradle.kts` — Android Gradle + Compose setup
- `app/src/main/AndroidManifest.xml` — Internet/Camera permissions + `vouy://pair` deep-link intent filter
- `app/src/main/java/com/vouy/mobile/Theme.kt` — Minimal Vouy theme presets (`Paper`, `Graphite`, `Midnight`, `Sky`, `Sage`, `Linen`) and soft animated sky wash (`AnimatedSkyWash`)
- `app/src/main/java/com/vouy/mobile/VouyClient.kt` — `SharedPreferences` persistence, `vouy://pair` / JSON parser, and `HttpURLConnection` remote client (`/health`, `/auth/login`, `/api/status`, `/api/projects`, `/api/task`, `/api/tides/trigger`)
- `app/src/main/java/com/vouy/mobile/MainActivity.kt` — Home, Chats Drawer (`ModalNavigationDrawer`), Crew chat, 2-column More Grid, and QR/URL Pairing overlay

## Open in Android Studio

1. Open `dev/mobile/android/` as an existing Gradle project in Android Studio.
2. Sync Gradle and run on an emulator or Android device (API 26+).
3. To enable live camera QR scanning inside `PairingOverlay`, bind CameraX `PreviewView` + ML Kit `BarcodeScanning` to `client.parseQrPayload(rawValue)`.
