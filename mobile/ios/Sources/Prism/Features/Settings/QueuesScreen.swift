import PrismCore
import PrismShared
import SwiftUI
import UserNotifications

/// How a schedule is said in words and made from pickers.
nonisolated enum Plan {
    enum Repeat: Hashable, Sendable { case once, daily, days }

    static func repeats(_ s: Schedule) -> Repeat { s.onceDate != nil ? .once : s.days.isEmpty || s.days.count == 7 ? .daily : .days }

    /// "Daily at 02:00", "Weekdays at 02:00", "24 Dec at 02:00".
    static func summary(_ s: Schedule) -> String {
        let at = s.startTime ?? "—"
        if let once = s.onceDate { return t("{date} at {time}", ["date": day(once), "time": at]) }
        let days = [UInt8](s.days).sorted()
        if days.isEmpty || days.count == 7 { return t("Daily at {time}", ["time": at]) }
        if days == [1, 2, 3, 4, 5] { return t("Weekdays at {time}", ["time": at]) }
        if days == [6, 7] { return t("Weekends at {time}", ["time": at]) }
        return t("{days} at {time}", ["days": days.map { weekday(Int($0)) }.joined(separator: " "), "time": at])
    }

    /// The core's own queue comes without a time and would never start.
    static func switched(_ s: Schedule, _ on: Bool) -> Schedule {
        var s = s
        s.enabled = on
        if on, s.startTime == nil { s.startTime = first }
        return s
    }

    /// When a queue starts until the user picks a time; the same on Android.
    static let first = "01:00"

    private static let names = [tk("Mo"), tk("Tu"), tk("We"), tk("Th"), tk("Fr"), tk("Sa"), tk("Su")]
    private static let full = [tk("Monday"), tk("Tuesday"), tk("Wednesday"), tk("Thursday"), tk("Friday"), tk("Saturday"), tk("Sunday")]
    /// 1 = Monday.
    static func weekday(_ n: Int, full: Bool = false) -> String { (1...7).contains(n) ? t(key: (full ? self.full : names)[n - 1]) : "" }

    private static func day(_ text: String) -> String { date(text).map { Calendar.current.isDateInToday($0) ? t("Today") : words($0) } ?? text }

    static func words(_ d: Date) -> String {
        if Language.shared.code == "cs" {
            let c = Calendar.current.dateComponents([.day, .month], from: d)
            return "\(c.day ?? 0).\u{A0}\(c.month ?? 0)."
        }
        return d.formatted(Date.FormatStyle(locale: Language.shared.locale).day().month(.abbreviated))
    }

    /// With the year.
    static func full(_ d: Date) -> String {
        let year = String(Calendar(identifier: .gregorian).component(.year, from: d))
        return switch Language.shared.code {
        case "cs": words(d) + "\u{A0}" + year
        case "zh": year + "年" + words(d)
        default: words(d) + " " + year
        }
    }

    /// "02:00" on any day; the core's times are local.
    static func time(_ text: String?, on day: Date = Date()) -> Date? {
        let p = (text ?? "").split(separator: ":").compactMap { Int($0) }
        guard p.count >= 2, (0..<24).contains(p[0]), (0..<60).contains(p[1]) else { return nil }
        return Calendar.current.date(bySettingHour: p[0], minute: p[1], second: 0, of: day)
    }

    static func time(_ d: Date) -> String {
        let c = Calendar.current.dateComponents([.hour, .minute], from: d)
        return two(c.hour ?? 0) + ":" + two(c.minute ?? 0)
    }

    /// Noon, so no clock change moves it to another day.
    static func date(_ text: String?) -> Date? {
        let p = (text ?? "").split(separator: "-").compactMap { Int($0) }
        guard p.count == 3 else { return nil }
        return Calendar(identifier: .gregorian).date(from: DateComponents(year: p[0], month: p[1], day: p[2], hour: 12))
    }

    static func date(_ d: Date) -> String {
        let c = Calendar(identifier: .gregorian).dateComponents([.year, .month, .day], from: d)
        return "\(c.year ?? 2026)-" + two(c.month ?? 1) + "-" + two(c.day ?? 1)
    }

    private static func two(_ n: Int) -> String { n < 10 ? "0\(n)" : "\(n)" }

    /// The day when this time comes next: today's may be over, and such a queue would never start.
    static func next(_ start: String?, after now: Date = Date()) -> String {
        let over = time(start, on: now).map { $0 <= now } ?? false
        return date(over ? Calendar.current.date(byAdding: .day, value: 1, to: now) ?? now : now)
    }

    /// The schedule with another way of repeating, as on the PC.
    static func repeating(_ s: Schedule, _ how: Repeat) -> Schedule {
        var s = s
        switch how {
        case .once: (s.onceDate, s.days) = (next(s.startTime), Data())
        case .daily: (s.onceDate, s.days) = (nil, Data())
        case .days: (s.onceDate, s.days) = (nil, s.days.isEmpty || s.days.count == 7 ? Data([1, 2, 3, 4, 5]) : s.days)
        }
        return s
    }
}

/// iOS doesn't wake an app at a given time. Instead it can remind: the notification comes at the
/// moment a queue should start, and Prism opened within half an hour starts it.
enum ScheduleReminder {
    static let id = "schedule"

    /// Call after a queue has changed and before the app goes to sleep.
    static func renew(_ store: PrismStore) async {
        let center = UNUserNotificationCenter.current()
        guard store.settings?.notifications ?? false, let core = store.core,
              let next = await Task.detached(operation: { core.nextScheduledStart() }).value,
              await center.notificationSettings().authorizationStatus == .authorized
        else { return center.removePendingNotificationRequests(withIdentifiers: [id]) }
        let at = Date(timeIntervalSince1970: Double(next) / 1000)
        guard at > Date() else { return }
        let content = UNMutableNotificationContent()
        content.title = t("It's time for the scheduled downloads")
        content.body = t("Open Prism and they start.")
        content.sound = .default
        content.userInfo = ["link": PrismLink.downloads.url?.absoluteString ?? ""]
        let when = Calendar.current.dateComponents([.year, .month, .day, .hour, .minute], from: at)
        try? await center.add(UNNotificationRequest(identifier: id, content: content, trigger: UNCalendarNotificationTrigger(dateMatching: when, repeats: false)))
    }
}

/// The queues with what they do now; `plans`: opened as Scheduler, with the next start on top.
struct QueuesScreen: View {
    let plans: Bool
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme
    @State private var open: Edited?
    @State private var next: Int64?
    /// Why no reminder comes, when none does.
    @State private var silent: Silence?
    @Environment(\.scenePhase) private var phase

    private enum Silence { case here, system }

    private struct Edited: Identifiable {
        var queue: Queue?
        var id: String { queue?.id ?? "new" }
    }

    var body: some View {
        let queues = store.openQueues
        SettingsFrame {
            Text(plans ? t("A queue can start and stop by itself, for example at night.") : t("A queue downloads a few files at a time, with its own limits.")).type(.body).foregroundStyle(theme.text2).padding(.bottom, 14)
            if plans {
                Card {
                    VStack(alignment: .leading, spacing: 10) {
                        HStack(spacing: 12) {
                            Icon("status-scheduled", size: 21).foregroundStyle(next == nil ? theme.text3 : theme.accent)
                            Text(next.map { t("Next run {time}", ["time": Self.when($0)]) } ?? t("Nothing is scheduled.")).type(.strong)
                        }
                        if silent == nil {
                            Text(t("iPhone and iPad don't let an app start at a given time. When it's time, Prism reminds you; open it within half an hour and the queue starts. With Prism open it starts by itself.")).type(.caption)
                                .foregroundStyle(theme.text2)
                        } else {
                            Text(t("iPhone and iPad don't let an app start at a given time, and notifications are off, so Prism can't remind you. The queue starts only while Prism is open.")).type(.caption)
                                .foregroundStyle(theme.text2)
                        }
                    }
                    .accessibilityElement(children: .combine)
                    if let silent {
                        ActionButton(silent == .here ? t("Turn on notifications") : t("Open settings"), icon: silent == .here ? "bell" : "settings", kind: .secondary, small: true) { await allow(silent) }
                            .padding(.top, 10)
                            .accessibilityIdentifier("plan.notify")
                    }
                }
                .padding(.bottom, 14)
            }
            Card(padding: 0) {
                VStack(spacing: 0) {
                    ForEach(queues, id: \.id) { q in
                        if q.id != queues.first?.id { SettingRule() }
                        ListRow(displayName(q.name), detail: about(q), detailColor: q.running ? theme.accent : nil, action: { open = Edited(queue: q) }) {
                            IconTile(q.schedule.enabled ? "status-scheduled" : "queue", tint: q.running ? nil : theme.text2)
                        } trailing: {
                            RunButton(queue: q)
                        }
                        .padding(.horizontal, 16)
                        .accessibilityIdentifier("queue.\(q.id)")
                    }
                }
            }
            ActionButton(t("New queue"), icon: "plus", kind: .secondary, wide: true) { open = Edited() }.padding(.top, 14)
        }
        .sheet(item: $open) { QueueEditor(queue: $0.queue, count: store.queues.count) }
        .task(id: Turn(queues: store.queues, active: phase == .active, on: store.settings?.notifications ?? false)) { await look() }
    }

    private struct Turn: Equatable {
        var queues: [Queue]
        var active: Bool
        var on: Bool
    }

    private func look() async {
        guard let core = store.core else { return }
        next = await Task.detached { core.nextScheduledStart() }.value
        // Somebody who plans before the first download was never asked.
        let center = UNUserNotificationCenter.current()
        let wanted = next != nil && store.settings?.notifications == true
        if wanted, await center.notificationSettings().authorizationStatus == .notDetermined {
            UserDefaults.standard.set(true, forKey: "askedNotifications")
            _ = try? await center.requestAuthorization(options: [.alert, .sound, .badge])
        }
        await ScheduleReminder.renew(store)
        let refused = await center.notificationSettings().authorizationStatus == .denied
        silent = next == nil ? nil : !wanted ? .here : refused ? .system : nil
    }

    private func allow(_ why: Silence) async {
        switch why {
        case .here:
            await actions.attempt { try await store.set("general.notifications", true) }
            await look()
        case .system: if let url = URL(string: UIApplication.openSettingsURLString) { await UIApplication.shared.open(url) }
        }
    }

    private func about(_ q: Queue) -> String {
        let files = store.items.count { $0.queueId == q.id && !$0.trashed && $0.status != .completed }
        return Format.line(
            q.running ? t("Running") : q.schedule.enabled ? Plan.summary(q.schedule) : t("Manual start"),
            files > 0 ? t("{count} files", ["count": files]) : nil, t("{count} at a time", ["count": q.maxConcurrent]),
            q.speedLimit > 0 ? Format.speed(q.speedLimit) : nil
        )
    }

    static func when(_ ms: Int64) -> String {
        let d = Date(timeIntervalSince1970: Double(ms) / 1000)
        let time = d.formatted(Date.FormatStyle(date: .omitted, time: .shortened, locale: Language.shared.locale))
        if Calendar.current.isDateInToday(d) { return t("Today {time}", ["time": time]) }
        if Calendar.current.isDateInTomorrow(d) { return t("Tomorrow {time}", ["time": time]) }
        return Plan.words(d) + " " + time
    }
}

private struct RunButton: View {
    let queue: Queue
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions

    var body: some View {
        IconButton(queue.running ? "stop-queue" : "start-queue", (queue.running ? t("Stop queue") : t("Start queue")) + ": " + displayName(queue.name), kind: .accent) {
            let (id, on) = (queue.id, queue.running)
            // Those the system has must come back first: the core stops only what it has.
            await actions.ours(on ? store.items.filter { $0.queueId == id }.map(\.id) : []) {
                await actions.attempt { try await store.run { on ? $0.stopQueue(id: id) : $0.startQueue(id: id) } }
            }
        }
    }
}

private struct QueueEditor: View {
    let queue: Queue?
    @State private var draft: Queue
    @State private var name: String
    @State private var rate = false
    @State private var problem: Problem?
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.dismiss) private var dismiss
    @Environment(\.theme) private var theme

    init(queue: Queue?, count: Int) {
        self.queue = queue
        let q = queue ?? Queue(
            id: "", name: "", maxConcurrent: 1, speedLimit: 0, position: Int64(count), builtin: false, running: false,
            schedule: Schedule(enabled: false, startTime: Plan.first, stopTime: nil, days: Data(), onceDate: nil, retryFailed: true, after: .nothing)
        )
        _draft = State(initialValue: q)
        _name = State(initialValue: queue.map { displayName($0.name) } ?? "")
    }

    private var result: Queue {
        var q = draft
        let typed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        // A queue of Prism's own that wasn't renamed keeps the core's name and its translation.
        if queue == nil || typed != displayName(q.name) { q.name = typed }
        if let now = store.queues.first(where: { $0.id == q.id }) { q.running = now.running }
        return q
    }

    private var changed: Bool {
        guard var old = queue else { return !name.isEmpty }
        old.running = result.running
        return old != result
    }

    var body: some View {
        let now = store.queues.first { $0.id == draft.id }
        Panel(queue == nil ? t("New queue") : displayName(queue?.name ?? ""), height: .tall, keep: changed) {
            Field(t("Queue name"), text: $name, problem: problem.map { t($0.text) }).onChange(of: name) { problem = nil }
            Card(padding: 0) {
                VStack(spacing: 0) {
                    SettingLine(title: t("Simultaneous"), hint: t("downloads at a time")) { stepper }
                        .padding(.horizontal, 16).padding(.vertical, 10)
                    SettingRule()
                    GoRow(title: t("Speed limit"), hint: t("for the whole queue"), value: SettingText.rate(Double(draft.speedLimit))) { rate = true }.padding(.horizontal, 16).padding(.vertical, 10)
                    SettingRule()
                    Toggle(isOn: Binding { draft.schedule.enabled } set: { draft.schedule = Plan.switched(draft.schedule, $0) }) { SettingName(title: t("Schedule")) }.toggleStyle(.prism).padding(.horizontal, 16).padding(.vertical, 10)
                    if draft.schedule.enabled { schedule }
                    // Also for a queue that is started by hand.
                    SettingRule()
                    Toggle(isOn: $draft.schedule.retryFailed) { SettingName(title: t("Retry failed downloads")) }.toggleStyle(.prism).padding(.horizontal, 16).padding(.vertical, 10)
                    SettingRule()
                    Toggle(isOn: Binding { draft.schedule.after == .sound } set: { draft.schedule.after = $0 ? .sound : .nothing }) { SettingName(title: t("Play a sound when the queue is finished")) }
                        .toggleStyle(.prism).padding(.horizontal, 16).padding(.vertical, 10)
                }
            }
            if let now, !files.isEmpty { QueueFiles(queue: now, files: files) }
            if let queue, !queue.builtin {
                ActionButton(t("Delete queue"), icon: "trash", kind: .danger, wide: true) {
                    // Nothing is lost by it, so nothing is asked. What runs in it stops, and that is said.
                    let stays = files.isEmpty ? "" : "\n" + t("Its downloads stay in the list and can be started one by one.")
                    dismiss.forSure()
                    Cleared.shared.clear(.queue(queue.id), t("Deleted: {name}", ["name": displayName(queue.name)]) + stays, actions.notices) { [store] in
                        _ = try await store.run { try $0.deleteQueue(id: queue.id) }
                    }
                }
            }
        } footer: {
            ActionButton(queue == nil ? t("Create queue") : t("Save"), wide: true) { await save() }
                .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty || (queue != nil && !changed))
        }
        .sheet(isPresented: $rate) {
            RatePanel(title: t("Queue speed limit"), value: Double(draft.speedLimit)) { v, _ in draft.speedLimit = UInt64(v) }
        }
    }

    private var files: [Item] {
        guard queue != nil else { return [] }
        return store.items.filter { $0.queueId == draft.id && !$0.trashed && $0.status != .completed }.sorted { $0.position < $1.position }
    }

    private var stepper: some View {
        HStack(spacing: 2) {
            IconButton("minus", t("Simultaneous") + ": " + t("Fewer"), kind: .bare, size: 19) { if draft.maxConcurrent > 1 { draft.maxConcurrent -= 1 } }.disabled(draft.maxConcurrent <= 1)
            Text("\(draft.maxConcurrent)").type(.strong, digits: true).frame(minWidth: 26)
            IconButton("plus", t("Simultaneous") + ": " + t("More (number)"), kind: .bare, size: 19) { if draft.maxConcurrent < 16 { draft.maxConcurrent += 1 } }.disabled(draft.maxConcurrent >= 16)
        }
        .background(theme.control, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
    }

    private var schedule: some View {
        VStack(alignment: .leading, spacing: 14) {
            Segments(
                t("Repeat"), [.init(.once, t("Once")), .init(.daily, t("Every day")), .init(.days, t("On days"))],
                value: Binding { Plan.repeats(draft.schedule) } set: { draft.schedule = Plan.repeating(draft.schedule, $0) }
            )
            if Plan.repeats(draft.schedule) == .days { weekdays }
            if draft.schedule.onceDate != nil {
                DatePicker(selection: Binding { Plan.date(draft.schedule.onceDate) ?? Date() } set: { draft.schedule.onceDate = Plan.date($0) }, in: Calendar.current.startOfDay(for: Date())..., displayedComponents: .date) {
                    Text(t("Date")).type(.strong)
                }
                .frame(minHeight: 44)
            }
            DatePicker(selection: Binding { Plan.time(draft.schedule.startTime) ?? Date() } set: {
                draft.schedule.startTime = Plan.time($0)
                // Today at a time that is over would never come.
                if draft.schedule.onceDate == Plan.date(Date()) { draft.schedule.onceDate = Plan.next(draft.schedule.startTime) }
            }, displayedComponents: .hourAndMinute) {
                Text(t("Start at")).type(.strong)
            }
            .frame(minHeight: 44)
            Toggle(isOn: Binding { draft.schedule.stopTime != nil } set: { draft.schedule.stopTime = $0 ? "07:00" : nil }) {
                SettingName(title: t("Stop at a time"), hint: t("Unfinished files pause and continue next time"))
            }
            .toggleStyle(.prism)
            if draft.schedule.stopTime != nil {
                DatePicker(selection: Binding { Plan.time(draft.schedule.stopTime) ?? Date() } set: { draft.schedule.stopTime = Plan.time($0) }, displayedComponents: .hourAndMinute) {
                    Text(t("Stop at")).type(.strong)
                }
                .frame(minHeight: 44)
            }
        }
        .padding(.horizontal, 16)
        .padding(.bottom, 14)
    }

    private var weekdays: some View {
        HStack(spacing: 4) {
            ForEach(1...7, id: \.self) { n in
                let on = draft.schedule.days.contains(UInt8(n))
                Button {
                    var days = Set(draft.schedule.days)
                    if days.remove(UInt8(n)) == nil { days.insert(UInt8(n)) }
                    // No day at all would mean every day.
                    if !days.isEmpty { draft.schedule.days = Data(days.sorted()) }
                } label: {
                    Text(Plan.weekday(n)).type(.label).lineLimit(1).minimumScaleFactor(0.6)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .foregroundStyle(on ? theme.onSolid : theme.text2)
                        .background(on ? theme.solid : theme.control, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                        .contentShape(Rectangle())
                }
                .buttonStyle(PressStyle())
                .accessibilityLabel(Plan.weekday(n, full: true))
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
    }

    private func save() async {
        let q = result
        do {
            _ = try await store.run { try $0.saveQueue(queue: q) }
            dismiss()
        } catch { problem = Problem(error) }
    }
}

/// The files of a queue in the order they will go.
private struct QueueFiles: View {
    let queue: Queue
    let files: [Item]
    @Environment(PrismStore.self) private var store
    @Environment(Actions.self) private var actions
    @Environment(\.theme) private var theme

    var body: some View {
        Text(t("Files in queue")).type(.headline).accessibilityAddTraits(.isHeader).padding(.top, 4)
        LazyVStack(spacing: 0) {
            ForEach(Array(files.enumerated()), id: \.element.id) { i, item in
                HStack(spacing: 4) {
                    Text("\(i + 1)").type(.caption, digits: true).foregroundStyle(theme.text3).frame(minWidth: 26, alignment: .leading)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(item.title).type(.body).lineLimit(1).truncationMode(.middle)
                        Text(Format.line(item.look().title, item.size.map { Format.bytes($0) })).type(.caption).foregroundStyle(theme.text2)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    if i > 0 { IconButton("arrow-up", t("Move up in queue") + ": " + item.title, kind: .bare, size: 19) { await move(item, -1) } }
                    if i < files.count - 1 { IconButton("arrow-down", t("Move down in queue") + ": " + item.title, kind: .bare, size: 19) { await move(item, 1) } }
                }
                .frame(minHeight: 52)
            }
        }
    }

    private func move(_ item: Item, _ by: Int64) async {
        await actions.attempt { try await store.run { $0.moveInQueue(ids: [item.id], by: by) } }
    }
}
