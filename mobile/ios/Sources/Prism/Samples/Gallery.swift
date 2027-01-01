#if PRISM_GALLERY
import PrismCore
import PrismShared
import SwiftUI

/// Every component on a page, and screens with sample data, instead of the app:
/// `python mobile/ios/tools/sim.py build run --gallery --isim "-- -page rows -theme light"`.
/// Arguments: -page (names below), -theme dark|light, -accent, -lang cs|en, -scale 80…140, -noglass 1, -open (what opens over it).
struct Gallery: View {
    private let args = UserDefaults.standard
    @State private var parts = Parts()

    /// What a screen needs around it.
    @Observable
    final class Parts {
        let store: PrismStore
        let nav = Navigation(keeps: false)
        let notices = Notices()
        let actions: Actions

        init() {
            let page = UserDefaults.standard.string(forKey: "page") ?? ""
            store = page == "empty" ? Sample.empty : page == "idle" ? Sample.idle : page == "long" ? Sample.long : Sample.busy
            actions = Actions(store: store, notices: notices)
        }
    }

    var body: some View {
        page
            .environment(parts.store).environment(parts.nav).environment(parts.notices).environment(parts.actions).environment(AppModel.shared)
            .prismLook(settings)
            .onAppear {
                Language.shared.use(args.string(forKey: "lang") ?? "cs")
                switch args.string(forKey: "open") {
                case "add": parts.nav.sheet = .add("")
                case "item": parts.nav.show(item: "a")
                case "mobile": parts.store.hear([.mobileDataQuestion(ids: ["a", "b"], size: 3_800_000_000)])
                case "later":
                    parts.nav.show(item: "a")
                    Task {
                        try? await Task.sleep(for: .seconds(2))
                        parts.store.hear([.mobileDataQuestion(ids: ["b"], size: 420_000_000)])
                    }
                case "both":
                    parts.nav.show(item: "a")
                    parts.store.hear([.mobileDataQuestion(ids: ["b"], size: 420_000_000)])
                case "licences": parts.nav.push(.screen("licences"))
                case "missing": parts.nav.push(.screen("nothing"))
                case "failed":
                    parts.nav.sheet = .add("")
                    parts.notices.fail(Problem(tk("The file can't be read."), fix: .retry))
                case "undo": parts.notices.undo("Odebráno 1 stahování") {}
                case "error": parts.notices.fail(Problem(tk("The file can't be read."), fix: .retry))
                default: break
                }
            }
    }

    private var settings: AppSettings {
        var s = AppSettings.preview
        s.theme = args.string(forKey: "theme") == "light" ? .light : .dark
        s.accent = args.string(forKey: "accent") ?? "prism"
        s.uiScale = UInt32(clamping: args.integer(forKey: "scale")) == 0 ? 100 : UInt32(clamping: args.integer(forKey: "scale"))
        s.lightweight = args.bool(forKey: "lightweight")
        s.glass = !args.bool(forKey: "noglass")
        return s
    }

    @ViewBuilder private var page: some View {
        switch args.string(forKey: "page") {
        case "buttons": sheet { ButtonsPage() }
        case "rows": sheet { RowsPage() }
        case "states": sheet { StatesPage() }
        case "glass": GlassPage()
        case "panel": sheet { RowsPage() }.sheet(isPresented: .constant(true)) { SamplePanel() }
        case "onboarding": OnboardingScreen()
        default: ZStack { Backdrop(); Shell() }
        }
    }

    private func sheet(@ViewBuilder _ content: () -> some View) -> some View {
        ZStack {
            Backdrop()
            ScrollView { VStack(alignment: .leading, spacing: 18) { content() }.padding(20) }
        }
    }
}

private struct ButtonsPage: View {
    @State private var on = true
    @State private var kind = "Video"
    @State private var value = 40.0
    @State private var text = "https://example.com/film.mp4"
    @State private var secret = "tajné"
    @State private var search = ""

    var body: some View {
        ActionButton("Stáhnout", icon: "download", wide: true) { try? await Task.sleep(for: .seconds(2)) }
        HStack {
            ActionButton("Druhé", kind: .secondary) {}
            ActionButton("Tiché", kind: .ghost) {}
            ActionButton("Smazat", icon: "trash", kind: .danger) {}
        }
        HStack {
            ActionButton("Malé", icon: "plus", small: true) {}
            ActionButton("Vypnuté", small: true) {}.disabled(true)
            IconButton("pause", "Pozastavit") {}
            IconButton("settings", "Nastavení", kind: .bare) {}
            IconButton("play", "Spustit", kind: .accent) {}
        }
        ChipRow {
            Chip("Video", icon: "video", on: kind == "Video") { kind = "Video" }
            Chip("Zvuk", icon: "music", count: 12, on: kind == "Zvuk") { kind = "Zvuk" }
            Chip("Dokumenty", on: kind == "D") { kind = "D" }
        }
        Segments("Vzhled", [.init("Video", "Video"), .init("Zvuk", "Zvuk"), .init("D", "Titulky")], value: $kind)
        Toggle("Přepínač s delším popisem, který se zalomí", isOn: $on).toggleStyle(.prism)
        ValueSlider("Hlasitost", value: $value, range: 0...100, step: 5) { "\(Int($0)) %" }
        Field("Odkaz", prompt: "https://", text: $text, icon: "link", plain: true)
        Field("Heslo", text: $secret, icon: "lock", secret: true)
        Field("Název", text: $text, problem: "Tento název už se používá.")
        SearchField("Hledat stahování", text: $search)
    }
}

/// Everything that is glass over something colourful, so it can be judged.
private struct GlassPage: View {
    @Environment(\.theme) private var theme
    @State private var kind = "Vše"

    var body: some View {
        ZStack {
            Backdrop()
            Screen {
                ScreenHeader("Sklo") {
                    IconButton("search", "Hledat") {}
                    IconButton("settings", "Nastavení", dot: true) {}
                }
            } content: {
                ChipRow { ForEach(["Vše", "Video", "Hudba", "Dokumenty", "Obrázky"], id: \.self) { k in Chip(k, on: k == kind) { kind = k } } }.padding(.bottom, 12)
                ForEach(0..<24, id: \.self) { i in
                    HStack(spacing: 12) {
                        RoundedRectangle(cornerRadius: Look.inner, style: .continuous).fill(theme.spectrum(i + 1)).frame(width: 120, height: 68)
                        VStack(alignment: .leading) {
                            Text("Severní moře, díl \(i + 1)").type(.strong)
                            Text("1080p · 240 MB").type(.caption).foregroundStyle(theme.text2)
                        }
                    }
                    .padding(.vertical, 6)
                }
            }
            .floatingFooter {
                VStack(spacing: 12) {
                    HStack(spacing: 4) {
                        Text("3 vybrané").type(.strong)
                        Spacer(minLength: 0)
                        IconButton("pause", "Pozastavit") {}
                        IconButton("trash", "Smazat") {}
                        IconButton("more", "Další", kind: .bare) {}
                    }
                    .padding(.leading, 18).padding(.trailing, 8).frame(height: 60)
                    .glassPlate()
                    HStack(spacing: 10) {
                        ActionButton("Stáhnout", icon: "download", wide: true) {}
                        ActionButton("Později", kind: .secondary) {}
                    }
                }
            }
        }
    }
}

private struct SamplePanel: View {
    @State private var kind = "Video"
    @State private var on = true
    @State private var name = "Severní moře.mp4"

    var body: some View {
        Panel("Stáhnout video") {
            Segments("Co", [.init("Video", "Video"), .init("Zvuk", "Jen zvuk")], value: $kind)
            Field("Název", text: $name, icon: "rename")
            VStack(spacing: 0) {
                ListRow("Složka", detail: "Filmy", icon: "folder") {}
                InsetLine()
                ListRow("Titulky", detail: "Čeština", icon: "subtitle") {}
            }
            Toggle(isOn: $on) { Text("Jen přes Wi-Fi").type(.body) }.toggleStyle(.prism)
            ChipRow { ForEach(["1080p", "720p", "480p"], id: \.self) { k in Chip(k, on: k == "1080p") {} } }
        } footer: {
            VStack(spacing: 8) {
                ActionButton("Stáhnout", icon: "download", wide: true) {}
                HStack(spacing: 8) {
                    ActionButton("Později", kind: .secondary, wide: true) {}
                    ActionButton("Smazat", kind: .danger, wide: true) {}
                }
            }
        }
    }
}

private struct RowsPage: View {
    @Environment(PrismStore.self) private var store

    var body: some View {
        SectionHeader("Karta") { Text("vpravo").type(.caption) }
        Card {
            ListRow("Úložiště", detail: "Volné místo 41 GB", icon: "hard-drive") {}
            InsetLine()
            ListRow("Fronty", icon: "queue") {}
            InsetLine()
            HStack {
                ActionButton("Vysypat", kind: .secondary, small: true) {}
                ActionButton("Smazat", kind: .danger, small: true) {}
                ActionButton("Uložit", small: true) {}
                Chip("Čip", on: true) {}
                IconButton("star", "Oblíbené") {}
            }
        }
        SectionHeader("Stahování")
        ForEach(store.items, id: \.id) { ItemRow(item: $0) }
        ForEach(store.items, id: \.id) { StatusLabel(look: $0.look(store.live($0.id).progress)) }
        ProgressBeam(fraction: 0.4, active: true)
        ProgressBeam(fraction: nil, active: true)
    }
}

private struct StatesPage: View {
    var body: some View {
        EmptyState("Zatím žádné soubory", text: "Co stáhnete, najdete tady.", button: ("Přidat stahování", "plus", {}))
        ProblemState(problem: Problem(tk("The file can't be read."), detail: "EIO 5", fix: .retry)) { _ in }
        SkeletonRows(count: 3)
        HeroStrip()
    }
}
#endif
