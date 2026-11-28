// swift-tools-version:6.0
import PackageDescription

let package = Package(
    name: "clawdcord",
    platforms: [.macOS(.v14)],
    targets: [
        .target(name: "StatusCore"),
        .executableTarget(name: "clawdcord", dependencies: ["StatusCore"]),
        .testTarget(name: "StatusCoreTests", dependencies: ["StatusCore"]),
    ],
    swiftLanguageModes: [.v5]
)
