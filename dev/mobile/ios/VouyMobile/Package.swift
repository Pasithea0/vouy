// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "VouyMobile",
    platforms: [
        .iOS(.v17)
    ],
    products: [
        .library(
            name: "VouyMobile",
            targets: ["VouyMobile"]
        )
    ],
    targets: [
        .target(
            name: "VouyMobile",
            path: ".",
            exclude: [
                "Info.plist"
            ],
            sources: [
                "VouyMobileApp.swift",
                "Theme.swift",
                "Models.swift",
                "ServerClient.swift",
                "ContentView.swift",
                "HomeView.swift",
                "DrawerView.swift",
                "MoreView.swift",
                "CrewView.swift",
                "PairingView.swift",
                "QRScannerView.swift"
            ]
        )
    ]
)
