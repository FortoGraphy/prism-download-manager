import Foundation

/// Files that come with the app. An extension finds the app it is part of.
public enum AppFiles {
    /// `Prism.app`, also from `Prism.app/PlugIns/PrismShare.appex`.
    public static let app: Bundle = {
        var url = Bundle.main.bundleURL
        while url.pathExtension != "app", url.pathComponents.count > 1 { url.deleteLastPathComponent() }
        return url.pathExtension == "app" ? Bundle(url: url) ?? .main : .main
    }()

    public static var isExtension: Bool { Bundle.main.bundleURL.pathExtension == "appex" }

    /// `path` inside the app; packaging tools that flatten folders are fine too.
    public static func url(_ path: String) -> URL? {
        for root in roots {
            for at in [root.appendingPathComponent(path), root.appendingPathComponent((path as NSString).lastPathComponent)]
            where FileManager.default.fileExists(atPath: at.path) {
                return at
            }
        }
        return nil
    }

    private static let roots: [URL] = {
        var list = [Bundle.main.bundleURL, app.bundleURL]
        #if DEBUG
        // Tests run without the app around them.
        if let own = ProcessInfo.processInfo.environment["PRISM_RESOURCES"] { list.append(URL(fileURLWithPath: own)) }
        #endif
        return list
    }()

    /// The app's own ID. Sideloading tools change it, so it is never written in the code.
    public static var bundleID: String { app.bundleIdentifier ?? "app.prism.mobile" }

    public static var version: String {
        app.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0"
    }

    /// The version as people read it. The system takes only numbers for its own.
    public static var shownVersion: String { version + " beta" }

    /// Grows with every build, also when the version stays: "20261225.1143".
    public static var build: String { app.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "" }
}
