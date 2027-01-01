import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// A page with a video: something above it, the picture, something below it. The full screen,
/// turning the phone, the status bar and the brightness are its business. Prism Tube uses it too:
///
///     PlayerStage(player: .shared, leave: { … }) { header } below: { description }
struct PlayerStage<Top: View, Below: View>: View {
    let player: Player
    /// The picture was pulled down: the page closes and the small player goes on.
    let leave: () -> Void
    /// Kept as what makes them: as values they would be copied at every level (see `Part`).
    let top: () -> Top
    let below: () -> Below

    @State private var light: CGFloat?
    @Environment(\.calm) private var calm

    init(player: Player, leave: @escaping () -> Void, @ViewBuilder top: @escaping () -> Top, @ViewBuilder below: @escaping () -> Below) {
        self.player = player
        self.leave = leave
        self.top = top
        self.below = below
    }

    var body: some View {
        GeometryReader { g in
            let low = g.size.height < 480 && g.size.width > g.size.height
            let filled = player.full || low
            VStack(spacing: 0) {
                if !filled { Part(make: top) }
                PlayerView(player: player, full: filled, safe: filled ? g.safeAreaInsets : EdgeInsets(), toggleFull: { fill(!filled) }, pulled: leave)
                    .frame(height: filled ? nil : height(g.size))
                if !filled { Part(make: below).frame(maxWidth: 900).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top) }
            }
            .ignoresSafeArea(edges: filled ? .all : [])
            .statusBarHidden(filled)
            .persistentSystemOverlays(filled ? .hidden : .automatic)
        }
        .onAppear {
            light = UIScreen.main.brightness
            player.page(true)
        }
        .onDisappear {
            player.page(false)
            if player.full {
                player.full = false
                Self.turn(nil)
            }
            // The brightness of the film isn't the brightness of the phone.
            if let light, abs(UIScreen.main.brightness - light) > 0.01 { UIScreen.main.brightness = light }
        }
    }

    /// As high as the picture is, but the page below keeps some room.
    private func height(_ size: CGSize) -> CGFloat {
        let shape = player.shape ?? CGSize(width: 16, height: 9)
        return min(size.width * shape.height / max(1, shape.width), size.height * 0.62).rounded()
    }

    private func fill(_ on: Bool) {
        withAnimation(Moves.change(calm)) { player.full = on }
        // A tall video fills a phone as it is held.
        let wide = (player.shape.map { $0.width >= $0.height }) ?? true
        Self.turn(on ? wide : nil)
    }

    /// Turns a phone to its side (`true`), or back (`nil`). iPads turn only with the hand.
    static func turn(_ side: Bool?) {
        guard UIDevice.current.userInterfaceIdiom == .phone, side != false,
              let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first(where: { $0.activationState == .foregroundActive })
        else { return }
        scene.requestGeometryUpdate(.iOS(interfaceOrientations: side == true ? .landscapeRight : .portrait))
    }
}
