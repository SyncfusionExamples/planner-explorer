// swift-tools-version:6.0
// SPDX-License-Identifier: Apache-2.0
// SwiftPM manifest for running the MarkdownCore unit tests quickly: `swift test` (also run by `./build.sh test`).
// The app itself is built from project.yml (XcodeGen).
import PackageDescription

let package = Package(
    name: "MarkdownCore",
    platforms: [.macOS("26.0")],
    products: [.library(name: "MarkdownCore", targets: ["MarkdownCore"])],
    targets: [
        .target(name: "MarkdownCore", path: "Sources/MarkdownCore", swiftSettings: [.swiftLanguageMode(.v5)]),
        .testTarget(name: "MarkdownCoreTests", dependencies: ["MarkdownCore"], path: "Tests/MarkdownCoreTests",
                    swiftSettings: [.swiftLanguageMode(.v5)]),
    ]
)
