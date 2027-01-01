import PrismCore
import PrismShared
import SwiftUI
import UIKit

@main
struct PrismApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    private let app = AppModel.shared

    #if !ISIM
    init() {
        #if DEBUG || targetEnvironment(simulator)
        StackMark.begin()
        #endif
        #if targetEnvironment(simulator)
        Ends.begin()
        #endif
    }
    #endif

    var body: some Scene {
        WindowGroup {
            #if PRISM_GALLERY
            Gallery()
            #else
            Root()
                .background(Finger.Watch())
                .environment(app)
                .environment(app.store)
                .environment(app.nav)
                .environment(app.notices)
                .environment(app.actions)
                .prismLook(app.store.settings)
                .onOpenURL { app.open($0) }
            #endif
        }
    }
}

final class AppDelegate: NSObject, UIApplicationDelegate {
    func application(_: UIApplication, didFinishLaunchingWithOptions _: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        #if !PRISM_GALLERY
        AppModel.shared.launched()
        #endif
        return true
    }

    /// The user throws Prism away while it runs: nothing goes on, so nothing may say so.
    func applicationWillTerminate(_: UIApplication) {
        #if !PRISM_GALLERY
        AppModel.shared.nav.saveNow()
        LiveActivities.endAll()
        #endif
    }

    /// The system has finished something for us while Prism slept.
    func application(_: UIApplication, handleEventsForBackgroundURLSession id: String, completionHandler: @escaping () -> Void) {
        let done = Handler(run: completionHandler)
        if id == SystemDownloads.sessionID {
            SystemDownloads.shared.woken { done.call() }
        } else if id == SharedFetch.sessionID {
            SharedFetch.shared.attach(finished: { _ in Task { @MainActor in AppModel.shared.inbox.take() } }, done: { done.call() })
        } else {
            completionHandler()
        }
    }

    /// The system's callback: it must be called on the main thread, once. After it Prism sleeps.
    private nonisolated struct Handler: @unchecked Sendable {
        let run: () -> Void
        func call() {
            Task { @MainActor in
                await AppModel.shared.background.woken()
                run()
            }
        }
    }
}

/// The app, or why it can't start.
struct Root: View {
    @Environment(AppModel.self) private var app
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme
    @State private var late = false

    var body: some View {
        ZStack {
            Backdrop()
            switch store.phase {
            case .ready: Shell()
            case .starting:
                // Usually over before anybody could read a word.
                PrismMark(size: 72, white: theme.dark)
                    .opacity(late ? 1 : 0)
                    .task {
                        try? await Task.sleep(for: .milliseconds(300))
                        withAnimation(.easeOut(duration: 0.2)) { late = true }
                    }
                    .accessibilityElement()
                    .accessibilityLabel(t("Prism is starting"))
            case .failed(let problem):
                // Whatever helps is outside of Prism; from here only another try is possible.
                ProblemState(problem: Problem(text: problem.text, detail: problem.detail, fix: .retry)) { _ in await app.start() }
            }
        }
    }
}
