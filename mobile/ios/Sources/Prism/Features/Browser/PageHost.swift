import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// The place where the web view of the shown tab lives. Web views outlive it: they belong to
/// their tabs.
struct PageHost: UIViewControllerRepresentable {
    let page: WebPage?
    /// What the bars of the browser cover at the top and at the bottom.
    let top, bottom: CGFloat

    func makeUIViewController(context: Context) -> PageHolder { PageHolder() }

    func updateUIViewController(_ holder: PageHolder, context: Context) {
        holder.show(page?.view)
        holder.leave(top: top, bottom: bottom)
    }

    static func dismantleUIViewController(_ holder: PageHolder, coordinator: ()) { holder.show(nil) }
}

final class PageHolder: UIViewController {
    private weak var shown: UIView?
    private var free = UIEdgeInsets.zero

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
    }

    func show(_ new: UIView?) {
        guard new !== shown || new?.superview !== view else { return }
        // It may already stand elsewhere, as when a window is made again.
        if shown?.superview === view { shown?.removeFromSuperview() }
        shown = new
        guard let new else { return }
        new.frame = view.bounds
        new.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(new)
        #if ISIM
        room(new)
        #endif
    }

    /// Pages begin under the address and end above the bar, what is fixed to their edges too; when
    /// they scroll they go under both.
    func leave(top: CGFloat, bottom: CGFloat) {
        let new = UIEdgeInsets(top: top, left: 0, bottom: bottom, right: 0)
        guard free != new else { return }
        free = new
        #if ISIM
        shown.map(room)
        #else
        additionalSafeAreaInsets = new
        #endif
    }

    #if ISIM
    /// isim's web view doesn't look at the safe area.
    private func room(_ v: UIView) {
        let bars = view.window?.safeAreaInsets ?? .zero
        v.autoresizingMask = []
        v.frame = CGRect(x: 0, y: free.top + bars.top, width: view.bounds.width, height: max(0, view.bounds.height - free.top - bars.top))
        (v as? PrismWebView)?.scrollView.contentInset.bottom = free.bottom + (free.bottom > 0 ? bars.bottom : 0)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        shown.map(room)
    }
    #endif
}

extension View {
    /// Under the clock and the home indicator too; the web view knows about them.
    func edgeToEdge() -> some View {
        #if !ISIM
        ignoresSafeArea(.container)
        #else
        // Exactly to the edges: `room` counts from there. `underBars` reaches further.
        let bars = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first?.windows.first?.safeAreaInsets ?? .zero
        return padding(.top, -bars.top).padding(.bottom, -bars.bottom)
        #endif
    }
}
