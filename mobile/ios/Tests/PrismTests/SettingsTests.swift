import Foundation
@testable import Prism
import PrismCore
import PrismShared
import XCTest

/// Settings with the real core: everything of the schema is connected, and everything can be
/// changed and is still there after a restart.
@MainActor
final class SettingsTests: XCTestCase {
    private var place = URL(fileURLWithPath: "/")

    override func setUp() async throws {
        place = FileManager.default.temporaryDirectory.appendingPathComponent("settings-\(UUID().uuidString)", isDirectory: true)
        for name in ["data", "cache", "files"] { try FileManager.default.createDirectory(at: place.appendingPathComponent(name), withIntermediateDirectories: true) }
    }

    override func tearDown() async throws { try? FileManager.default.removeItem(at: place) }

    private func core() throws -> Core {
        let config = StartConfig(
            dataDir: place.appendingPathComponent("data").path, cacheDir: place.appendingPathComponent("cache").path, downloadDir: place.appendingPathComponent("files").path,
            toolsDir: Bundle.main.bundlePath, os: .ios, osVersion: "26.0", deviceModel: "iPhone17,1", deviceName: "iPhone", tablet: false, appVersion: "1.0.0", locale: "cs-CZ"
        )
        return try startPrism(config: config, listener: EventPipe())
    }

    func testEverythingInTheSchemaIsConnected() throws {
        let core = try core()
        defer { core.shutdown() }
        let sections = core.settingsSchema()
        XCTAssertGreaterThan(sections.count, 10)
        for section in sections {
            XCTAssertTrue(Glyph.exists(section.icon), "no icon \(section.icon) of \(section.id)")
            XCTAssertFalse(section.groups.isEmpty, "\(section.id) is empty")
            for row in section.groups.flatMap(\.rows) {
                let name = "\(section.id): \(row.path.isEmpty ? row.title : row.path)"
                switch row.kind {
                case .action(let id): XCTAssertNotNil(SettingAction(rawValue: id), "\(name): action \(id) does nothing")
                case .screen(let id): XCTAssertNotNil(SettingScreen(rawValue: id), "\(name): screen \(id) doesn't exist")
                case .info(let id): XCTAssertNotNil(SettingInfo(rawValue: id), "\(name): nobody fills \(id)")
                case .sound(let kind): XCTAssertNotNil(SoundKind(rawValue: kind), "\(name): no sound \(kind)")
                case .link(let url): XCTAssertEqual(URL(string: url)?.scheme, "https", name)
                case .segments(let choices), .choices(let choices): XCTAssertGreaterThan(choices.count, 1, name)
                case .number(let min, let max, _, _): XCTAssertLessThan(min, max, name)
                default: break
                }
            }
        }
    }

    func testEverythingCanBeChangedAndStays() throws {
        var core = try core()
        let rows = core.settingsSchema().flatMap(\.groups).flatMap(\.rows).filter { !$0.path.isEmpty }
        XCTAssertGreaterThan(rows.count, 100)
        var changed: [String: String] = [:]
        // First the ones others depend on, as they stand in the schema.
        for row in rows where changed[row.path] == nil {
            let before = Values(core.settings().json)
            XCTAssertNotNil(before[row.path], "\(row.path) isn't in the settings")
            guard let new = other(row, before) else { continue }
            do {
                let after = Values(try core.setSetting(path: row.path, value: new.json).json)
                XCTAssertTrue(same(after, row.path, new.json), "\(row.path) should be \(new.json) and is \(String(describing: after[row.path]))")
                changed[row.path] = new.json
            } catch { XCTFail("\(row.path) = \(new.json): \(error)") }
        }
        // Both were turned on, and this one turns the limit off at every start.
        if changed["downloads.limiterOffOnStart"] == "true" { changed["downloads.speedLimiterEnabled"] = "false" }
        core.shutdown()
        core = try self.core()
        defer { core.shutdown() }
        let kept = Values(core.settings().json)
        for (path, json) in changed { XCTAssertTrue(same(kept, path, json), "\(path) was \(json) and after the start is \(String(describing: kept[path]))") }
        print("settings changed and kept: \(changed.count) of \(Set(rows.map(\.path)).count)")
    }

    /// The core keeps a share like 0.65 in a shorter number, so the last places differ.
    private func same(_ v: Values, _ path: String, _ json: String) -> Bool {
        v.has(path, json) || (Double(json).map { v[path] is NSNumber && abs(v.number(path) - $0) < 0.0001 } ?? false)
    }

    /// Something else than there is now, that the row itself could write.
    private func other(_ row: SettingsRow, _ now: Values) -> SettingValue? {
        switch row.kind {
        case .switch: return .flag(!now.flag(row.path))
        case .segments(let choices), .choices(let choices): return choices.first { !now.has(row.path, $0.value) }.map { .json($0.value) }
        case .number(let min, let max, let step, _):
            let range = Double(min)...Double(max), old = now.number(row.path)
            let up = SettingText.step(old, by: Double(step), up: true, range)
            return .number(up == old ? SettingText.step(old, by: Double(step), up: false, range) : up)
        case .slider(let min, let max, let step): return .number(now.number(row.path) + step <= max ? now.number(row.path) + step : min)
        case .rate: return .number(now.number(row.path) == 0 ? 2_097_152 : 0)
        case .rates: return .list([1_048_576.0, 3_145_728.0])
        case .text(_, let secret): return .text(row.path.lowercased().contains("proxy") ? "http://127.0.0.1:8080" : secret ? "1234" : "Test")
        case .accent: return "#ff8800"
        // Need something that has to exist: a folder, a file, a list with its own form.
        case .tags, .folder, .sound, .action, .screen, .link, .info: return nil
        }
    }
}

final class SettingHelpersTests: XCTestCase {
    func testValues() {
        let v = Values(#"{"a":{"b":true,"n":1},"list":["x"]}"#)
        XCTAssertTrue(v.flag("a.b"))
        XCTAssertTrue(v.has("a.n", "1.0"))
        XCTAssertEqual(v.with("a.b", "false").flag("a.b"), false)
        XCTAssertEqual(v.with("a.b", "false").number("a.n"), 1, "the rest stays")
        XCTAssertNil(v["a.nothing.here"])
        XCTAssertNil(Values("not json")["a"])
    }

    func testNumbers() {
        XCTAssertEqual(SettingText.parse("1,5"), 1.5)
        XCTAssertNil(SettingText.parse("-3"))
        XCTAssertNil(SettingText.parse("1e9"))
        XCTAssertEqual(SettingText.step(1, by: 5, up: true, 0...20), 5)
        XCTAssertEqual(SettingText.step(20, by: 5, up: true, 0...20), 20)
        XCTAssertEqual(SettingText.step(7, by: 5, up: false, 0...20), 5)
        XCTAssertEqual(SettingText.fit(900, 0...20), 20)
    }

    /// The core's own queue has no time; switched on it would never start.
    func testAScheduleHasATime() {
        let bare = Schedule(enabled: false, startTime: nil, stopTime: nil, days: Data(), onceDate: nil, retryFailed: true, after: .nothing)
        XCTAssertEqual(Plan.switched(bare, true).startTime, "01:00")
        XCTAssertNil(Plan.switched(bare, false).startTime)
        var own = bare
        own.startTime = "23:30"
        XCTAssertEqual(Plan.switched(own, true).startTime, "23:30")
    }

    /// Chosen at two in the afternoon, today at one at night would never come.
    func testOnceIsInTheFuture() {
        let now = Plan.time("14:00")!
        let (today, tomorrow) = (Plan.date(now), Plan.date(now.addingTimeInterval(24 * 3600)))
        XCTAssertEqual(Plan.next("01:00", after: now), tomorrow)
        XCTAssertEqual(Plan.next("14:00", after: now), tomorrow)
        XCTAssertEqual(Plan.next("14:01", after: now), today)
        XCTAssertEqual(Plan.next(nil, after: now), today)
    }

    func testSearchWithoutAccents() {
        let row = SettingsRow(path: "general.language", title: "Language", hint: nil, kind: .switch(inverted: false), showIf: nil, advanced: false)
        XCTAssertEqual(SettingsSearch.plain("Česky"), "cesky")
        XCTAssertFalse(row.title.isEmpty)
    }
}
