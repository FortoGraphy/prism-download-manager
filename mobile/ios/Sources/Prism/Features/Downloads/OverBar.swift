import PrismCore
import PrismShared
import SwiftUI
import UIKit

/// What stands over the bar of the app: one thing at a time, the same on both systems. First a message
/// (Undo, an error), then the slip of a download, then the small player (`FindsBar` of a web page has its
/// own place above it). What loses isn't drawn and comes back when its turn comes. While something is being
/// picked in a list there is nothing: the bar of the selection is there.
struct OverBar: View {
    /// Something plays small.
    let mini: Bool
    /// Messages and slips are said here, not in a sheet or over a film.
    let messages: Bool
    @Environment(Notices.self) private var notices
    @Environment(Navigation.self) private var nav
    @Environment(\.calm) private var calm
    private let slip = Slip.shared

    enum Turn { case picking, message, slip, player }

    static func turn(picking: Bool, message: Bool, slip: Bool) -> Turn {
        picking ? .picking : message ? .message : slip ? .slip : .player
    }

    var body: some View {
        let turn = Self.turn(picking: Self.picks(nav), message: messages && notices.current != nil, slip: messages && slip.speaks)
        ZStack(alignment: .bottom) {
            if mini {
                // It stays alive: its picture would begin black again.
                MiniPlayer()
                    .opacity(turn == .player ? 1 : 0)
                    .allowsHitTesting(turn == .player)
                    .accessibilityHidden(turn != .player)
                    .transition(Moves.from(.bottom, calm))
            }
            if messages {
                // Always there, also when nothing is drawn: a sheet that began on the slip hangs on it.
                SlipBar(shown: turn == .slip)
                NoticeBar(shown: turn == .message)
            }
        }
        .frame(maxWidth: .infinity)
        .animation(Moves.change(calm), value: turn)
        // Under a message or a sheet the slip isn't seen, so its time doesn't run.
        .onChange(of: turn == .slip, initial: true) { _, seen in slip.seen = seen }
        .onChange(of: messages) { _, on in slip.covered(!on) }
        // A new download is said at once. Only what asks for an answer keeps its place.
        .onChange(of: slip.now) { _, new in if new != nil, let n = notices.current, n.passes { notices.close() } }
    }

    static func picks(_ nav: Navigation) -> Bool {
        nav.page == nil && (nav.tab == .downloads && Home.shared.picking || nav.tab == .files && Shelf.shared.picking)
    }

    /// The bottom of what stands here for a screen of its own that comes in this place. The room of the
    /// small player is counted into `room.bar`; when it isn't drawn, there is nothing under it.
    static func place(_ room: Room, _ nav: Navigation) -> CGFloat {
        guard Player.shared.isMini, nav.page == nil else { return room.bar }
        return max(0, room.bar - MiniPlayer.height - (room.kind == .narrow ? 14 : 16))
    }
}
