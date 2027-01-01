#if targetEnvironment(simulator) && !ISIM
import Foundation

/// Ends Prism on purpose a few seconds after its start, so that the walk (mobile/ios/Walk) can prove
/// what the next start says about it: `-prismEnds trap`. No build for a phone has this.
enum Ends {
    static func begin() {
        guard let how = UserDefaults.standard.string(forKey: "prismEnds") else { return }
        Task {
            try? await Task.sleep(for: .seconds(4))
            switch how {
            case "stack": print(deeper(1))
            case "exception": NSException(name: .invalidArgumentException, reason: "no file at https://example.com/secret.zip").raise()
            case "thread": Thread.detachNewThread { print([Int]()[how.count]) }
            default: print([Int]()[how.count])
            }
        }
    }

    private static func deeper(_ n: Int) -> Int { withUnsafeTemporaryAllocation(of: Int.self, capacity: 512) { p in p[0] = n; return n < 0 ? p[0] : deeper(n + 1) + p[0] } }
}
#endif
