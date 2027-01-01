// swift-tools-version: 6.2
import Foundation
import PackageDescription

// The Rust core comes as a static library made by `mobile/tools/core-ios.*`:
// `Core/lib/<device|simulator>/libprism_mobile.a`, with its C header in `Core/FFI`.
let core = ProcessInfo.processInfo.environment["PRISM_CORE"] ?? "device"
let root = Context.packageDirectory

// An extension starts in Foundation's _NSExtensionMain, so nothing calls our code directly: keep
// and export what the system looks for, and leave room in the header for the signature.
func extensionLink(_ symbol: String) -> [LinkerSetting] {
    [.unsafeFlags(["-Xlinker", "-u", "-Xlinker", symbol, "-Xlinker", "-export_dynamic", "-Xlinker", "-headerpad", "-Xlinker", "0x4000"])]
}

// The programs themselves, for `mobile/tools/ipa.py`. xtool makes its own around the libraries.
let programs: [Target] = ProcessInfo.processInfo.environment["PRISM_PROGRAMS"] == nil ? [] : [
    program("PrismApp", of: "Prism", in: "Bundle/App", ["-rpath", "@executable_path/Frameworks"]),
    program("PrismShareExtension", of: "PrismShare", in: "Bundle/Share", ["-e", "_NSExtensionMain"]),
    program("PrismWidgetExtension", of: "PrismWidget", in: "Bundle/Widget", ["-e", "_NSExtensionMain"]),
]

func program(_ name: String, of code: String, in path: String, _ link: [String]) -> Target {
    .executableTarget(
        name: name, dependencies: [.init(stringLiteral: code)], path: path,
        linkerSettings: [.linkedFramework("Foundation"), .unsafeFlags(link.flatMap { ["-Xlinker", $0] })]
    )
}

// Apple calls some blocks on threads of its own without saying so in its headers. In Swift 6 a closure
// written on the main actor checks that and ends the whole app. Prism's own code moves such calls to the
// main thread; this turns the checks off for those nobody has found yet.
let calm: [SwiftSetting] = [.unsafeFlags(["-Xfrontend", "-disable-dynamic-actor-isolation"])]

let package = Package(
    name: "Prism",
    platforms: [.iOS(.v17)],
    products: [
        .library(name: "Prism", targets: ["Prism"]),
        .library(name: "PrismShare", targets: ["PrismShare"]),
        .library(name: "PrismWidget", targets: ["PrismWidget"]),
    ],
    targets: [
        .target(name: "prism_mobileFFI", path: "Core/FFI"),
        // The core calls ffmpeg and yt-dlp through this.
        .target(name: "PrismTools", linkerSettings: [.linkedFramework("CoreFoundation")]),
        .target(
            name: "PrismCore",
            dependencies: ["prism_mobileFFI", "PrismTools"],
            path: "Core/Swift",
            swiftSettings: [.swiftLanguageMode(.v5)],
            linkerSettings: [
                .unsafeFlags(["-L\(root)/Core/lib/\(core)"]),
                .linkedLibrary("prism_mobile"),
                .linkedLibrary("c++"),
                .linkedLibrary("resolv"),
                .linkedFramework("Security"),
                .linkedFramework("CoreFoundation"),
                .linkedFramework("SystemConfiguration"),
            ]
        ),
        .target(name: "PrismShared", swiftSettings: calm),
        .target(
            name: "Prism",
            dependencies: ["PrismCore", "PrismShared"],
            // Screens live on the main actor; what doesn't says so.
            swiftSettings: [.defaultIsolation(MainActor.self)] + calm,
            linkerSettings: [.unsafeFlags(["-Xlinker", "-headerpad", "-Xlinker", "0x4000"])]
        ),
        .target(name: "PrismShare", dependencies: ["PrismShared"], swiftSettings: calm, linkerSettings: extensionLink("_OBJC_CLASS_$_ShareViewController")),
        .target(name: "PrismWidget", dependencies: ["PrismShared"], swiftSettings: calm, linkerSettings: extensionLink("_main")),
        .testTarget(name: "PrismTests", dependencies: ["Prism"]),
    ] + programs,
    swiftLanguageModes: [.v6]
)
