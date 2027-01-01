import PrismShared
import SwiftUI

/// What a part of the app is for. It is said once, when the user opens the part for the first time.
struct TabIntro {
    struct Row {
        let icon: String
        let title: String
        let detail: String
    }

    let tab: Navigation.Tab
    let title: String
    let lead: String
    let rows: [Row]

    static let files = TabIntro(tab: .files, title: tk("Files"), lead: tk("Everything you've downloaded, sorted and at hand."), rows: [
        Row(icon: "video", title: tk("Play it right here"), detail: tk("Videos, music and pictures, also without internet")),
        Row(icon: "convert", title: tk("Cut, convert or make a GIF"), detail: tk("Hold a file, or tap its three dots")),
        Row(icon: "file-archive", title: tk("Open archives"), detail: tk("ZIP, 7z and RAR, also with a password")),
        Row(icon: "share-up", title: tk("Pass it on"), detail: tk("To another app, to your photos or to another device")),
    ])
    static let browser = TabIntro(tab: .browser, title: tk("Prism Browser"), lead: tk("Open a page and take what's on it."), rows: [
        Row(icon: "download", title: tk("Download right from the page"), detail: tk("When there is a video or a file, a button shows up at the bottom")),
        Row(icon: "play", title: tk("Prism Tube"), detail: tk("Search, play and download videos and music, no account needed")),
        Row(icon: "eye-off", title: tk("Private tabs"), detail: tk("Nothing you open in them stays in the history")),
        Row(icon: "star", title: tk("Tabs, bookmarks and history"), detail: tk("Everything you know from other browsers")),
    ])
    static let send = TabIntro(tab: .send, title: tk("Prism Send"), lead: tk("Send files between your devices over the home network."), rows: [
        Row(icon: "phone", title: tk("Phone, tablet and computer"), detail: tk("With Prism, or with the free LocalSend app")),
        Row(icon: "shield", title: tk("Encrypted and without the internet"), detail: tk("Straight from one device to the other")),
        Row(icon: "check", title: tk("You confirm everything"), detail: tk("Without you nothing is saved")),
    ])

    static func of(_ tab: Navigation.Tab) -> TabIntro? {
        switch tab {
        case .files: files
        case .browser: browser
        case .send: send
        case .downloads, .settings: nil
        }
    }

    // Downloads begin with the welcome, and Prism Send has its introduction on its own screen: nobody is
    // looked for before the user says so.

    private static func key(_ tab: Navigation.Tab) -> String { "intro." + tab.rawValue }

    /// Whether this part should introduce itself now; it does it only once.
    static func take(_ tab: Navigation.Tab, _ prefs: UserDefaults = .standard) -> Bool {
        guard tab == .files || tab == .browser, !prefs.bool(forKey: key(tab)) else { return false }
        prefs.set(true, forKey: key(tab))
        return true
    }

    /// The welcome was opened again from Settings: the parts introduce themselves again, too.
    static func again(_ prefs: UserDefaults = .standard) { for tab in [Navigation.Tab.files, .browser] { prefs.removeObject(forKey: key(tab)) } }
}

/// The whole window, as the welcome.
struct IntroScreen: View {
    let intro: TabIntro
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        ZStack {
            Backdrop()
            VStack(spacing: 0) {
                GeometryReader { g in
                    ScrollView {
                        IntroBody(intro: intro)
                            .frame(maxWidth: 460)
                            .padding(.horizontal, 24)
                            .frame(maxWidth: .infinity)
                            .padding(.bottom, 24)
                            // On a tall iPad it would hang at the upper edge over an empty screen.
                            .frame(minHeight: g.size.height, alignment: g.size.height > 820 ? .center : .top)
                    }
                    .scrollBounceBehavior(.basedOnSize)
                }
                ActionButton(t("Get started"), wide: true) { dismiss() }
                    .accessibilityIdentifier("intro.done")
                    .frame(maxWidth: 460)
                    .padding(.horizontal, 20)
                    .padding(.top, 8)
                    .padding(.bottom, 16)
            }
        }
    }
}

/// The light of the part falls on a picture of what is done there; under it, what it can do, one after
/// another.
struct IntroBody: View {
    let intro: TabIntro
    /// The name of the screen is above it already.
    var named = false
    @State private var lit = 0
    @Environment(\.calm) private var calm
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 0) {
            ZStack(alignment: .top) {
                IntroLight(color: theme.ray(intro.tab.ray)).frame(width: 330, height: 250)
                picture.frame(width: 300, height: 206).padding(.top, 34)
            }
            // On its own screen it leaves room for the words under the button.
            .scaleEffect(named ? 0.84 : 1, anchor: .top)
            .measured()
            .frame(height: named ? 210 : 250, alignment: .top)
            // A picture: its words don't grow with the text size.
            .dynamicTypeSize(...DynamicTypeSize.large)
            .accessibilityHidden(true)
            VStack(spacing: 8) {
                if !named { Text(t(key: intro.title)).type(.title).accessibilityAddTraits(.isHeader) }
                Text(t(key: intro.lead)).type(named ? .title2 : .body).foregroundStyle(named ? theme.text : theme.text2)
            }
            .multilineTextAlignment(.center)
            .fixedSize(horizontal: false, vertical: true)
            .measured()
            .padding(.top, 14)
            VStack(alignment: .leading, spacing: named ? 14 : 18) {
                ForEach(Array(intro.rows.enumerated()), id: \.offset) { i, row in
                    HStack(spacing: 14) {
                        IconTile(row.icon, tint: theme.rayInk(i), side: 44)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(t(key: row.title)).type(.strong)
                            Text(t(key: row.detail)).type(.caption).foregroundStyle(theme.text2)
                        }
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .measured()
                    .opacity(i < lit ? 1 : 0)
                    .accessibilityElement(children: .combine)
                }
            }
            .measured()
            .padding(.top, named ? 20 : 26)
        }
        .measured()
        .task {
            if calm { return lit = intro.rows.count }
            try? await Task.sleep(for: .milliseconds(260))
            while lit < intro.rows.count, !Task.isCancelled {
                withAnimation(.easeOut(duration: 0.3)) { lit += 1 }
                try? await Task.sleep(for: .milliseconds(90))
            }
        }
    }

    @ViewBuilder private var picture: some View {
        switch intro.tab {
        case .files: FilesPicture()
        case .browser: PagePicture()
        case .send: RadarPicture()
        case .downloads, .settings: EmptyView()
        }
    }
}

/// The light on the open tab in the bar, here from the upper edge and large.
private struct IntroLight: View {
    let color: Color
    @Environment(\.theme) private var theme

    var body: some View {
        ZStack(alignment: .top) {
            Cone().fill(LinearGradient(colors: [color.opacity(theme.dark ? 0.4 : 0.32), color.opacity(0)], startPoint: .top, endPoint: .bottom))
            Capsule().fill(color).frame(width: 96, height: 5).shadow(color: color.opacity(theme.lightweight ? 0 : 0.9), radius: 10)
        }
    }

    private nonisolated struct Cone: Shape {
        func path(in r: CGRect) -> SwiftUI.Path {
            SwiftUI.Path { p in
                p.move(to: CGPoint(x: r.midX - 44, y: r.minY + 2))
                p.addLine(to: CGPoint(x: r.midX + 44, y: r.minY + 2))
                p.addLine(to: CGPoint(x: r.maxX, y: r.maxY))
                p.addLine(to: CGPoint(x: r.minX, y: r.maxY))
                p.closeSubpath()
            }
        }
    }
}

/// A picture that is played: the colours of the prism and a play sign.
private struct PlayPicture: View {
    let sign: CGFloat
    @Environment(\.theme) private var theme

    var body: some View {
        LinearGradient(colors: [theme.ray(0), theme.ray(1), theme.ray(2)], startPoint: .topLeading, endPoint: .bottomTrailing).opacity(theme.dark ? 0.75 : 0.85)
            .overlay {
                Icon("play", size: sign * 0.5, grows: false).foregroundStyle(.white).frame(width: sign, height: sign)
                    .background(.black.opacity(0.38), in: Circle())
            }
    }
}

/// Three files that fan out.
private struct FilesPicture: View {
    @State private var out = false
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    var body: some View {
        ZStack {
            file("file-audio", "type-audio").rotationEffect(.degrees(out ? -12 : 0)).offset(x: out ? -88 : 0, y: out ? 14 : 0)
            file("file-document", "type-document").rotationEffect(.degrees(out ? 12 : 0)).offset(x: out ? 88 : 0, y: out ? 14 : 0)
            plate(width: 124, height: 146, ink: theme.type("type-video")) {
                VStack(alignment: .leading, spacing: 9) {
                    PlayPicture(sign: 40).frame(height: 86).clipShape(RoundedRectangle(cornerRadius: 13, style: .continuous))
                    line(78)
                    line(48)
                }
                .padding(11)
            }
        }
        .onAppear {
            if calm { out = true } else { withAnimation(.spring(duration: 0.7, bounce: 0.22).delay(0.15)) { out = true } }
        }
    }

    private func file(_ icon: String, _ tint: String) -> some View {
        let ink = theme.type(tint)
        return plate(width: 98, height: 122, ink: ink) {
            VStack(spacing: 10) {
                Icon(icon, size: 38, grows: false).foregroundStyle(ink).frame(height: 56)
                line(56)
                line(36)
            }
        }
    }

    private func plate(width: CGFloat, height: CGFloat, ink: Color, @ViewBuilder _ content: () -> some View) -> some View {
        let shape = RoundedRectangle(cornerRadius: 22, style: .continuous)
        return content().frame(width: width, height: height)
            .background { shape.fill(theme.dark ? theme.overlay : theme.raised).overlay(shape.fill(ink.opacity(theme.dark ? 0.13 : 0.09))) }
            .overlay { shape.strokeBorder(ink.opacity(0.5), lineWidth: 1) }
            .shadow(color: .black.opacity(theme.lightweight ? 0 : theme.dark ? 0.45 : 0.14), radius: 14, y: 8)
    }

    private func line(_ width: CGFloat) -> some View { Capsule().fill(theme.track).frame(width: width, height: 7) }
}

/// A page with a video, and the button that comes with it.
private struct PagePicture: View {
    @State private var found = false
    @Environment(\.theme) private var theme
    @Environment(\.calm) private var calm

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 24, style: .continuous)
        VStack(alignment: .leading, spacing: 11) {
            HStack(spacing: 8) {
                Icon("lock-closed", size: 13, grows: false).foregroundStyle(theme.text3)
                line(96)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 13)
            .frame(height: 32)
            .background(theme.well, in: Capsule())
            PlayPicture(sign: 44).frame(height: 104).clipShape(RoundedRectangle(cornerRadius: 15, style: .continuous))
            line(150)
            line(92)
        }
        .padding(13)
        .frame(width: 264, height: 204, alignment: .top)
        .background { shape.fill(theme.dark ? theme.overlay : theme.raised) }
        .overlay { shape.strokeBorder(theme.borderStrong, lineWidth: 1) }
        .shadow(color: .black.opacity(theme.lightweight ? 0 : theme.dark ? 0.45 : 0.14), radius: 16, y: 8)
        .overlay(alignment: .bottomTrailing) {
            HStack(spacing: 8) {
                Text(t("Download video")).type(.label).fontWeight(.semibold).lineLimit(1).fixedSize()
                Icon("download", size: 17, grows: false)
            }
            .foregroundStyle(theme.onSolid)
            .padding(.leading, 17)
            .padding(.trailing, 14)
            .frame(height: 42)
            .background(theme.solid, in: Capsule())
            .shadow(color: theme.solid.opacity(theme.lightweight ? 0 : 0.5), radius: 12, y: 4)
            .scaleEffect(found ? 1 : 0.7)
            .opacity(found ? 1 : 0)
            .offset(x: 18, y: 8)
        }
        .onAppear {
            if calm { found = true } else { withAnimation(.spring(duration: 0.5, bounce: 0.3).delay(0.55)) { found = true } }
        }
    }

    private func line(_ width: CGFloat) -> some View { Capsule().fill(theme.track).frame(width: width, height: 7) }
}
