import PrismCore
import PrismShared
import SwiftUI

/// Sums and labels of the statistics; the same rules as StatisticsSection.tsx on the PC.
nonisolated enum Stats {
    /// A day as the core writes it: "2026-12-02", on this phone's clock.
    static func key(_ d: Date) -> String { Plan.date(d) }

    /// The last `n` days, oldest first and today last.
    static func last(_ n: Int, now: Date = Date()) -> [String] {
        let calendar = Calendar(identifier: .gregorian)
        let noon = calendar.date(bySettingHour: 12, minute: 0, second: 0, of: now) ?? now
        return (0..<n).reversed().compactMap { calendar.date(byAdding: .day, value: -$0, to: noon) }.map(key)
    }

    static func sum(_ days: [Total], _ keys: [String]) -> (files: UInt64, bytes: UInt64) {
        let want = Set(keys)
        return days.filter { want.contains($0.key) }.reduce((0, 0)) { ($0.0 + $1.files, $0.1 + $1.bytes) }
    }

    /// Lines of the chart up to `most` bytes: 0 and round steps of one unit.
    static func ticks(_ most: UInt64) -> [Double] {
        guard most > 0 else { return [0] }
        let most = Double(most)
        let unit = pow(1024, floor(log(most) / log(1024)))
        let v = most / unit
        let step = [1.0, 2, 5, 10, 20, 50, 100, 200, 500].first { v / $0 <= 4 } ?? 1000
        return (0...Int((v / step).rounded(.up))).map { Double($0) * step * unit }
    }

    /// Host names to hide, as the statistics keep them: from pasted addresses too, without
    /// "www." and "*.". nil when something isn't a name of a site.
    static func sites(_ entries: [String]) -> [String]? {
        var out: [String] = []
        for e in entries {
            var s = e.trimmingCharacters(in: .whitespaces)
            if s.hasPrefix("*.") { s.removeFirst(2) }
            guard var host = URLComponents(string: s.contains("://") ? s : "https://" + s)?.encodedHost?.lowercased() else { return nil }
            if host.hasPrefix("www.") { host.removeFirst(4) }
            if host.hasSuffix(".") { host.removeLast() }
            let ok = !host.isEmpty && host.split(separator: ".", omittingEmptySubsequences: false).allSatisfy { part in
                !part.isEmpty && part.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") }
            }
            guard ok else { return nil }
            if !out.contains(host) { out.append(host) }
        }
        return out
    }
}

/// How much Prism has downloaded, when, and from where.
struct StatisticsScreen: View {
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme
    @Environment(\.dynamicTypeSize) private var size
    @State private var again = 0
    @State private var hiding = false

    private struct Turn: Equatable {
        var hidden: [String]
        var again: Int
    }

    var body: some View {
        let hidden = SettingsDesk.shared.values(store.settings).texts("hiddenStatisticsSites")
        SettingsFrame {
            Loading(id: Turn(hidden: hidden, again: again), slow: true) {
                guard let core = store.core else { throw Problem(tk("Prism is still starting."), fix: .retry) }
                return try await core.statistics()
            } content: { s in
                // Cleared, and it can still come back: it shows what it will be.
                all(Cleared.shared.hidden.contains(.statistics) ? Self.none : s, hidden)
            }
        }
        .refreshable { again += 1 }
        // A download that finishes while the page is open counts at once.
        .task { for await e in store.events() { if case .completed = e { again += 1 } } }
        .sheet(isPresented: $hiding) { HiddenSitesPanel() }
    }

    private static let none = Statistics(days: [], hosts: [], categories: [], total: Total(key: String(), files: 0, bytes: 0))

    @ViewBuilder private func all(_ s: Statistics, _ hidden: [String]) -> some View {
        let empty = s.total.files == 0
        Text(t("How much Prism downloaded, when, and from where. Counted on this device only.")).type(.body).foregroundStyle(theme.text2).padding(.bottom, 14)
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 10), count: size.isAccessibilitySize ? 1 : 2), spacing: 10) {
            tile(t("Today"), Stats.sum(s.days, Stats.last(1)))
            tile(t("Last 7 days"), Stats.sum(s.days, Stats.last(7)))
            tile(t("Last 30 days"), Stats.sum(s.days, Stats.last(30)))
            tile(t("All time"), (s.total.files, s.total.bytes))
        }
        SettingTitle(t("Last 30 days"))
        Card {
            if empty {
                HStack(spacing: 12) {
                    Icon("stats", size: 21).foregroundStyle(theme.text3)
                    Text(hidden.isEmpty ? t("Downloads count here once they finish.") : t("No downloads to show.")).type(.body).foregroundStyle(theme.text2)
                }
            } else {
                DaysChart(days: s.days)
            }
        }
        if !empty {
            SettingTitle(t("Top sites"))
            Ranking(rows: s.hosts.prefix(10).map { .init(id: $0.key.isEmpty ? "-" : $0.key, name: $0.key.isEmpty ? t("Other") : $0.key, icon: $0.key == "BitTorrent" ? "magnet" : "globe", total: $0) })
            SettingTitle(t("By category"))
            Ranking(rows: s.categories.map { c in
                let own = store.category(c.key)
                return .init(id: c.key, name: own.map { displayName($0.name) } ?? t("Other"), icon: own.map(CategoryIcon.of) ?? "other", total: c)
            })
        }
        SettingTitle(t("Options"))
        Card(padding: 0) {
            VStack(spacing: 0) {
                GoRow(title: t("Hidden sites"), hint: t("These sites aren't counted here, nor are their subdomains."), value: hidden.isEmpty ? t("Nothing yet") : hidden.count < 3 ? hidden.joined(separator: ", ") : "\(hidden.count)") { hiding = true }
                    .padding(.horizontal, 16).padding(.vertical, 10)
                SettingRule()
                VStack(alignment: .leading, spacing: 10) {
                    SettingName(
                        title: t("Counted on this device"),
                        hint: s.days.first.flatMap { Plan.date($0.key) }.map { t("Since {date}. Downloads removed from the list stay counted.", ["date": Plan.full($0)]) }
                            ?? t("Downloads removed from the list stay counted.")
                    )
                    ActionButton(t("Clear statistics"), icon: "trash", kind: .danger, small: true) {
                        Cleared.shared.clear(.statistics, t("The statistics start again from zero"), actions.notices) { [store, $again] in
                            try await store.run { try $0.clearStatistics() }
                            // The old numbers don't come back while the new ones are read.
                            $again.wrappedValue += 1
                            try? await Task.sleep(for: .milliseconds(400))
                        }
                    }
                    .disabled(Cleared.shared.hidden.contains(.statistics) || empty && hidden.isEmpty)
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private func tile(_ name: String, _ v: (files: UInt64, bytes: UInt64)) -> some View {
        Card(padding: 14) {
            VStack(alignment: .leading, spacing: 3) {
                Text(name).type(.caption).foregroundStyle(theme.text2)
                Text(Format.bytes(v.bytes)).type(.title2, digits: true).lineLimit(1).minimumScaleFactor(0.6)
                Text(t("{count} files", ["count": v.files])).type(.caption, digits: true).foregroundStyle(theme.text2)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// One column a day, today last. A tap on it says how much that day was.
private struct DaysChart: View {
    let days: [Total]
    @State private var picked: String?
    @Environment(\.theme) private var theme

    var body: some View {
        let keys = Stats.last(30)
        let by = Dictionary(days.map { ($0.key, $0) }) { a, _ in a }
        let values = keys.map { by[$0] ?? Total(key: $0, files: 0, bytes: 0) }
        let ticks = Stats.ticks(values.map(\.bytes).max() ?? 0)
        let top = max(ticks.last ?? 1, 1)
        let day = values.first { $0.key == picked }
        VStack(alignment: .leading, spacing: 8) {
            Text(day.map { Format.line(name($0.key), Format.bytes($0.bytes), t("{count} files", ["count": $0.files])) } ?? t("Tap a day to see it.")).type(.caption, digits: true)
                .foregroundStyle(day == nil ? theme.text3 : theme.text)
            GeometryReader { g in
                ZStack(alignment: .bottom) {
                    ForEach(ticks, id: \.self) { v in
                        HStack(spacing: 6) {
                            Text(v == 0 ? "0" : Format.bytes(UInt64(v), digits: 0)).type(.tiny, digits: true, most: 1).dynamicTypeSize(...DynamicTypeSize.large).foregroundStyle(theme.text3).frame(width: 48, alignment: .trailing)
                            Rectangle().fill(theme.divider).frame(height: 1)
                        }
                        .frame(height: 14)
                        .offset(y: 7 - (g.size.height - 14) * v / top)
                    }
                    HStack(alignment: .bottom, spacing: 2) {
                        ForEach(values, id: \.key) { d in
                            Button { picked = picked == d.key ? nil : d.key } label: {
                                VStack(spacing: 0) {
                                    Spacer(minLength: 0)
                                    if d.bytes > 0 {
                                        UnevenRoundedRectangle(topLeadingRadius: 3, topTrailingRadius: 3)
                                            .fill(picked == nil || picked == d.key ? theme.accent : theme.accent.opacity(0.35))
                                            .frame(height: max(3, (g.size.height - 14) * Double(d.bytes) / top))
                                    }
                                }
                                .frame(maxWidth: .infinity, maxHeight: .infinity)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.leading, 54)
                    .padding(.top, 14)
                }
            }
            .frame(height: 170)
            HStack {
                Text(name(keys.first ?? ""))
                Spacer()
                Text(name(keys[keys.count / 2]))
                Spacer()
                Text(t("Today"))
            }
            .type(.tiny, most: 1).foregroundStyle(theme.text3).padding(.leading, 54)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(t("Last 30 days"))
        .accessibilityValue(spoken(values))
    }

    private func name(_ key: String) -> String { Plan.date(key).map { Plan.words($0) } ?? key }

    private func spoken(_ values: [Total]) -> String {
        let sum = values.reduce((UInt64(0), UInt64(0))) { ($0.0 + $1.files, $0.1 + $1.bytes) }
        let most = values.max { $0.bytes < $1.bytes }
        return [Format.bytes(sum.1), t("{count} files", ["count": sum.0]), most.map { t("Most on {date}: {size}", ["date": name($0.key), "size": Format.bytes($0.bytes)]) }]
            .compactMap { $0 }.joined(separator: ", ")
    }
}

/// Most first, each with a bar as long as its share of the first.
private struct Ranking: View {
    struct Row: Identifiable {
        var id: String
        var name: String
        var icon: String
        var total: Total
    }

    let rows: [Row]
    @Environment(\.theme) private var theme

    var body: some View {
        let most = Double(max(1, rows.map(\.total.bytes).max() ?? 1))
        Card {
            VStack(spacing: 14) {
                ForEach(rows) { r in
                    VStack(spacing: 6) {
                        HStack(spacing: 8) {
                            Icon(r.icon, size: 17).foregroundStyle(theme.text2)
                            Text(r.name).type(.body).lineLimit(1).truncationMode(.middle).frame(maxWidth: .infinity, alignment: .leading)
                            Text(Format.line(Format.bytes(r.total.bytes), t("{count} files", ["count": r.total.files]))).type(.caption, digits: true).foregroundStyle(theme.text2)
                        }
                        ProgressBeam(fraction: max(0.01, Double(r.total.bytes) / most), active: false).accessibilityHidden(true)
                    }
                    .accessibilityElement(children: .combine)
                }
            }
        }
    }
}

private struct HiddenSitesPanel: View {
    @State private var text = ""
    @State private var problem: String?
    @Environment(PrismStore.self) private var store
    @Environment(\.theme) private var theme

    var body: some View {
        let all = SettingsDesk.shared.values(store.settings).texts("hiddenStatisticsSites")
        Panel(t("Hidden sites"), height: .half, keep: !text.isEmpty) {
            Text(t("Their subdomains are hidden too. Remove a site to see its statistics again.")).type(.body).foregroundStyle(theme.text2)
            HStack(alignment: .top, spacing: 8) {
                Field(t("Site"), prompt: "example.com", text: $text, problem: problem, plain: true, keyboard: .URL) { Task { await add(all) } }.onChange(of: text) { problem = nil }
                IconButton("plus", t("Add")) { await add(all) }.padding(.top, 3).disabled(text.isEmpty)
            }
            FlowRow { ForEach(all, id: \.self) { s in Tag(text: s) { await write(all.filter { $0 != s }) } } }
        }
    }

    private func add(_ all: [String]) async {
        guard let new = Stats.sites(SettingText.entries(text, secret: false)) else { return problem = t("Check the domain names and try again.") }
        if await write(all + new.filter { !all.contains($0) }) { text = "" }
    }

    @discardableResult private func write(_ all: [String]) async -> Bool {
        do {
            try await store.set("hiddenStatisticsSites", .list(all))
            return true
        } catch {
            problem = Problem(error).map { t($0.text) }
            return false
        }
    }
}
