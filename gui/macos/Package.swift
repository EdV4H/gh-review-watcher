// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "GhReviewWatcherBar",
    platforms: [.macOS(.v13)],
    products: [
        .executable(name: "GhReviewWatcherBar", targets: ["GhReviewWatcherBar"]),
        .library(name: "GhrwKit", targets: ["GhrwKit"]),
    ],
    targets: [
        // Protocol types, the socket connection and the board logic. No UI,
        // so it is covered by `swift test`.
        .target(name: "GhrwKit"),
        // The menu bar app (SwiftUI).
        .executableTarget(name: "GhReviewWatcherBar", dependencies: ["GhrwKit"]),
        .testTarget(name: "GhrwKitTests", dependencies: ["GhrwKit"]),
    ]
)
