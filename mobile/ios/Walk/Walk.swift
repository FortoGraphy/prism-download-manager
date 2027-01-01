import ObjectiveC
import XCTest

/// Walks through the installed app on Apple's simulator like a person, takes a picture of every
/// step and says where the app ended. Used by tools/walk.py; one broken step doesn't stop the rest.
/// The names are the identifiers of the app (`accessibilityIdentifier`), so they don't depend on the language.
final class Walk: XCTestCase {
    private let app = XCUIApplication(bundleIdentifier: "app.prism.mobile")
    private let system = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    private var step = 0
    private var pad: Bool { UIDevice.current.userInterfaceIdiom == .pad }

    private static let small = "https://proof.ovh.net/files/1Mb.dat"
    private static let video = "https://test-videos.co.uk/vids/bigbuckbunny/mp4/h264/360/Big_Buck_Bunny_360_10s_1MB.mp4"

    override class func setUp() {
        super.setUp()
        dontWaitForAnimations()
    }

    override func setUp() {
        continueAfterFailure = true
        // How much a step may take in all; one that got stuck must not eat the time of the others.
        executionTimeAllowance = 420
        // The place changes with every start: the end of the one before must not look like a crash of this one.
        XCUIDevice.shared.orientation = .portrait
        if name.contains("test8") { return }
        start(name.contains("test0") ? "en" : "cs")
    }

    // ----- tools

    /// XCTest waits up to a minute before every touch until nothing on the screen moves. A turning ring
    /// or a playing video never stops, so here a step looks for what it needs instead.
    private static func dontWaitForAnimations() {
        guard let process = NSClassFromString("XCUIApplicationProcess") else { return }
        let yes: @convention(block) (AnyObject) -> Bool = { _ in true }
        for name in ["shouldSkipPreEventQuiescence", "shouldSkipPostEventQuiescence"] {
            if let method = class_getInstanceMethod(process, NSSelectorFromString(name)) { method_setImplementation(method, imp_implementationWithBlock(yes)) }
        }
    }

    private func start(_ language: String = "cs", _ more: [String] = []) {
        app.launchArguments = ["-AppleLanguages", "(\(language))", "-AppleLocale", language == "en" ? "en_US" : "cs_CZ"] + more
        app.launch()
        skipWelcome()
        pause(1)
    }

    private func skipWelcome() {
        if let skip = find(["welcome.skip", "Přeskočit", "Skip"], 6) { skip.tap() }
    }

    private func say(_ text: String) { print("WALK \(name) \(text)") }
    private func pause(_ secs: Double) { Thread.sleep(forTimeInterval: secs) }

    /// What was wrong, once more as a failure of the test: the rest goes on.
    private func wrong(_ text: String) {
        say("WRONG \(text)")
        XCTFail(text)
    }

    private func all(_ names: [String], like: Bool, in place: XCUIApplication? = nil) -> XCUIElementQuery {
        let parts = names.map { NSPredicate(format: like ? "label CONTAINS[c] %@" : "identifier == %@ OR label ==[c] %@ OR placeholderValue ==[c] %@", argumentArray: like ? [$0] : [$0, $0, $0]) }
        return (place ?? app).descendants(matching: .any).matching(NSCompoundPredicate(orPredicateWithSubpredicates: parts))
    }

    /// Something that can be touched.
    private func find(_ names: [String], _ secs: Double = 8, like: Bool = false, in place: XCUIApplication? = nil) -> XCUIElement? {
        let all = all(names, like: like, in: place)
        let end = Date().addingTimeInterval(secs)
        repeat {
            for i in 0..<min(all.count, 6) {
                let e = all.element(boundBy: i)
                if e.exists, e.isHittable { return e }
            }
            pause(0.4)
        } while Date() < end
        return nil
    }

    @discardableResult
    private func tap(_ names: String..., secs: Double = 8, like: Bool = false, must: Bool = true) -> Bool {
        var e = find(names, min(secs, 3), like: like)
        if e == nil {
            // After the first downloads Prism offers notifications, over whatever is there.
            if let later = find(["Teď ne", "Not now"], 0.3) { later.tap(); pause(1) }
            e = find(names, max(0.5, secs - 3), like: like)
        }
        guard let e else {
            if must {
                wrong("not found: \(names)")
                tree("not-\(names[0])")
            }
            return false
        }
        e.tap()
        // A part opened for the first time says what it is for.
        if names[0].hasPrefix("tab."), let start = find(["intro.done"], 1) {
            pause(0.5)
            shot("intro-" + names[0].dropFirst(4))
            start.tap()
            pause(0.6)
        }
        return true
    }

    /// Everything on the screen with its names, for what a picture doesn't say.
    private func tree(_ what: String, of place: XCUIApplication? = nil) {
        guard let folder = ProcessInfo.processInfo.environment["SHOTS"] else { return }
        let file = "tree-\(what.filter { $0.isLetter || $0.isNumber || $0 == "-" }).txt"
        try? (place ?? app).debugDescription.write(to: URL(fileURLWithPath: folder).appendingPathComponent(file), atomically: true, encoding: .utf8)
    }

    /// The questions of the system: notifications, "Open in Prism?", the local network.
    private func answerSystem() {
        for word in ["Allow", "Povolit", "Allow While Using App", "Open", "Otevřít", "OK"] {
            let b = system.alerts.buttons.matching(NSPredicate(format: "label == %@", word)).firstMatch
            if b.exists, b.isHittable { b.tap(); say("system: \(word)"); return }
        }
    }

    private func picture(_ what: String) {
        step += 1
        let picture = XCUIScreen.main.screenshot()
        let file = "\(name.filter { $0.isLetter || $0.isNumber }.replacingOccurrences(of: "Walktest", with: ""))-\(String(format: "%02d", step))-\(what)"
        if let folder = ProcessInfo.processInfo.environment["SHOTS"] {
            try? picture.pngRepresentation.write(to: URL(fileURLWithPath: folder).appendingPathComponent(file + ".png"))
        }
        let a = XCTAttachment(screenshot: picture)
        a.name = file
        a.lifetime = .keepAlways
        add(a)
    }

    private func shot(_ what: String, after secs: Double = 1.5) {
        pause(secs)
        answerSystem()
        picture(what)
        guard app.state != .runningForeground else { return }
        wrong("Prism ended at \(what), state \(app.state.rawValue)")
        app.activate()
        // It may have ended before the introduction was put away: what follows would only find that.
        skipWelcome()
        pause(3)
    }

    @discardableResult
    private func write(_ text: String, into names: String...) -> Bool {
        guard let field = find(names, 8) else {
            wrong("no field: \(names)")
            tree("no-field-\(names[0])")
            return false
        }
        field.tap()
        pause(1)
        #if ISIM
        // The field that opens in the place of the tapped one isn't found by its XCTest.
        drive("type " + text.trimmingCharacters(in: .newlines).replacingOccurrences(of: ";", with: "\\;"))
        if text.hasSuffix("\n") { drive("key return") }
        return true
        #else
        let focused = app.descendants(matching: .any).matching(NSPredicate(format: "hasKeyboardFocus == YES")).firstMatch
        (focused.exists ? focused : field).typeText(text)
        return true
        #endif
    }

    #if ISIM
    /// A step of isim's own script; the program that runs the walk there gives it to the app (tools/sim.py).
    private func drive(_ step: String) {
        try? step.write(toFile: ProcessInfo.processInfo.environment["ISIM_LINK"] ?? "", atomically: true, encoding: .utf8)
        pause(0.5)
    }
    #endif

    /// A link that comes to Prism from elsewhere, as from the Share extension or a web page.
    private func link(_ address: String) {
        #if ISIM
        // isim has no XCUISystem.
        drive("openurl " + address)
        #else
        XCUIDevice.shared.system.open(URL(string: address)!)
        #endif
        pause(0.8)
        answerSystem()
    }

    private func add(_ link: String) -> String { "prism://add?url=" + link.addingPercentEncoding(withAllowedCharacters: .alphanumerics)! }

    /// A link in the panel for a new download, written by hand.
    private func offer(_ address: String) {
        #if ISIM
        // Its keyboard lies over the buttons of a sheet; Apple's lifts the sheet.
        link(add(address))
        #else
        tap("add")
        write(address, into: "add.url")
        #endif
    }

    /// Waits until something is there, without touching it.
    private func sees(_ names: String..., secs: Double, like: Bool = false) -> Bool { all(names, like: like).firstMatch.waitForExistence(timeout: secs) }

    /// Of a video that plays: whether its time really goes on, not only that a player is there.
    @discardableResult
    private func goesOn(_ what: String, secs: Double = 30) -> Bool {
        let bar = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == %@", "player.position")).firstMatch
        let end = Date().addingTimeInterval(secs)
        var seen: [String] = []
        repeat {
            // The controls go away by themselves; a tap on the picture brings them.
            if bar.exists { if let v = bar.value as? String, !v.isEmpty, v != seen.last { seen.append(v) } } else { touchPicture() }
            // On a slow computer the short film is at its end before there are three: "0:10 z 0:10".
            let words = seen.last?.components(separatedBy: " ") ?? []
            let over = seen.count == 2 && words.count > 1 && words.first == words.last
            if seen.count >= 3 || over { say("PLAYS \(what): \(seen.joined(separator: " | "))"); return true }
            pause(0.7)
        } while Date() < end
        wrong("\(what) doesn't play: \(seen)")
        tree("silent-\(what)")
        return false
    }

    private func touchPicture() {
        let player = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == %@", "player")).firstMatch
        if player.exists { player.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.2)).tap() }
    }

    /// Back as a person would: the arrow of Prism, or the one of the system.
    @discardableResult
    private func back() -> Bool {
        if let e = find(["back"], 1.5) { e.tap(); pause(0.8); return true }
        let bar = app.navigationBars.buttons.firstMatch
        if bar.exists, bar.isHittable { bar.tap(); pause(0.8); return true }
        if let e = find(["Zpět", "Back"], 1) { e.tap(); pause(0.8); return true }
        app.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0.5)).press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.85, dy: 0.5)))
        pause(0.8)
        return false
    }

    /// Waits for a file in the list to be done. `name`: a part of its name.
    private func done(_ name: String, secs: Double = 60) -> Bool {
        let row = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] %@ AND (label CONTAINS[c] %@ OR label CONTAINS[c] %@)", name, "Staženo", "Dokončeno")).firstMatch
        return row.waitForExistence(timeout: secs)
    }

    // ----- what a person does

    /// The home screen with real downloads, in English: a picture to show to people.
    func test0Look() {
        for link in [
            Self.video,
            "https://releases.ubuntu.com/26.04/ubuntu-26.04.1-desktop-amd64.iso",
            "https://cdimage.debian.org/debian-cd/current/amd64/iso-dvd/debian-13.8.0-amd64-DVD-1.iso",
            "https://download.blender.org/demo/movies/BBB/bbb_sunflower_2160p_60fps_normal.mp4.zip",
        ] {
            offer(link)
            tap("add.download", secs: 12)
            pause(1.5)
        }
        for n in 1...4 { shot("look-\(n)", after: 1.2) }
        // The big ones are only for the picture.
        for _ in 0..<2 { if let all = find(["Pause all"], 2) { all.tap(); break } }
    }

    /// A file from the web: the slip says that it began, it lands in the list and in the files. Then a
    /// video, its player, the full screen, on its side, and all the ways back.
    func test1File() {
        shot("home")
        tap("add")
        shot("add")
        #if ISIM
        offer(Self.small)
        #else
        write(Self.small, into: "add.url")
        #endif
        shot("add-link", after: 3)
        tap("add.download", secs: 12)
        if !sees("slip", secs: 5) { wrong("nothing says that the download began") }
        shot("begins", after: 0.2)
        if !done("1Mb") { wrong("1Mb.dat didn't finish"); tree("not-done") }
        shot("downloaded", after: 0.5)
        offer(Self.video)
        tap("add.download", secs: 12)
        shot("video-begins", after: 1)
        if tap("slip.show", secs: 6, must: false) { shot("slip-shows", after: 1.5) }
        pause(6)
        tap("tab.files")
        shot("files", after: 3)
        guard tap("Big_Buck", "Big Buck", secs: 10, like: true) else { return }
        shot("plays", after: 2)
        goesOn("file")
        XCUIDevice.shared.orientation = .landscapeLeft
        shot("plays-wide", after: 2.5)
        XCUIDevice.shared.orientation = .portrait
        pause(1.5)
        touchPicture()
        if tap("player.full", secs: 3, must: false) {
            shot("full", after: 2)
            touchPicture()
            tap("player.full", secs: 3, must: false)
        }
        pause(1)
        if find(["back"], 4) == nil { wrong("no way back from the player"); tree("no-back") }
        back()
        shot("small-player", after: 1.2)
        // The small player leads back to the page, and the bar of the app out of everything.
        if tap("player.mini", secs: 3, must: false) { shot("page-again", after: 1.5) }
        tap("tab.downloads", secs: 4)
        shot("out")
        tap("tab.files", secs: 4)
        shot("files-again")
    }

    /// A page with a video: it plays there, Prism finds it, says so, downloads it, and every way out works.
    func test2Web() {
        tap("tab.browser")
        shot("start")
        write("https://www.w3.org/2010/05/video/mediaevents.html\n", into: "browser.address")
        shot("page", after: 8)
        tap("play()", secs: 6, must: false)
        shot("page-plays", after: 4)
        if tap("browser.finds", "browser.get", secs: 12) {
            shot("finds", after: 1.5)
            // The arrow at the end of the first row; its name begins with "Stáhnout".
            if tap("Stáhnout", secs: 3, like: true) {
                if !sees("slip", "stage.runs", "stage.open", secs: 6) { wrong("nothing says that the download from the page began"); tree("no-slip") }
                shot("finds-download", after: 0.3)
            }
            if let close = find(["Zavřít"], 1.5) { close.tap() } else { app.swipeDown(velocity: .fast) }
        }
        // A web page that is itself a video.
        pause(1)
        tap("browser.menu", secs: 5)
        shot("menu", after: 1)
        tap("browser.home", secs: 4)
        shot("start-again", after: 1)
        if !sees("browser.return", secs: 4) { wrong("the page can't be returned to"); tree("no-return") }
        tap("browser.return", secs: 2, must: false)
        shot("returned", after: 2)
        tap("browser.back", secs: 4)
        shot("back", after: 2)
        tap("browser.tabs", secs: 4, must: false)
        shot("tabs", after: 1.2)
        tap("browser.tabs.back", secs: 3, must: false)
        // The way back led to the start page; the page is one tap from there.
        tap("browser.return", secs: 3, must: false)
        // Out of the browser, back to the page as it was, and with a second tap to its start.
        tap("tab.downloads", secs: 4)
        shot("out")
        if !sees("home", "add", secs: 4) { wrong("the bar doesn't lead out of the browser"); tree("not-out") }
        tap("tab.browser", secs: 4)
        shot("page-again", after: 1.2)
        if !sees("browser.back", secs: 4) { wrong("the page is gone after a visit to Downloads"); tree("page-gone") }
        tap("tab.browser", secs: 4)
        shot("start-by-the-bar", after: 1.2)
        if !sees("browser.return", secs: 4) { wrong("a second tap on Browser doesn't lead to its start"); tree("no-start") }
        tap("tab.downloads", secs: 4)
    }

    /// Prism Tube: search, play until the time goes on, download, all the ways back.
    func test3Tube() {
        tap("tab.browser")
        tap("Prism Tube", secs: 6)
        shot("tube", after: 6)
        tap("tube.search", secs: 6, must: false)
        write("Big Buck Bunny\n", into: "tube.search.field", "tube.search")
        shot("search", after: 8)
        guard let video = find(["tube.video"], 20) else {
            wrong("no videos were found")
            tree("tube-nothing")
            return
        }
        video.tap()
        shot("video", after: 3)
        goesOn("tube", secs: 60)
        shot("video-plays", after: 1)
        if tap("tube.download", secs: 8) {
            shot("download", after: 6)
            tap("add.download", "Stáhnout", secs: 12)
            if !sees("slip", "stage.runs", "stage.open", secs: 10) { wrong("nothing says that the video is downloading"); tree("tube-no-slip") }
            shot("download-begins", after: 0.5)
        }
        back()
        shot("small-player", after: 1.2)
        if !sees("player.mini", secs: 3) { wrong("the small player isn't there"); tree("no-mini") }
        app.terminate()
        start()
        tap("tab.downloads")
        shot("after-a-new-start", after: 14)
    }

    /// Every place and every part of Settings, the big panels too: they once filled the whole stack.
    func test4Places() {
        for tab in ["files", "browser", "send", "downloads"] {
            tap("tab." + tab)
            shot(tab, after: 1)
        }
        tap("settings", secs: 5)
        shot("settings", after: 1)
        for part in ["appearance", "general", "sounds", "downloads", "video", "torrents", "speed", "mobile", "connection", "prismBrowser", "prismTube", "send", "storage", "statistics", "backup", "advanced", "about"] {
            var row = find(["settings." + part], 1)
            // Step by step: a swipe runs past a row that was just under the bar.
            for _ in 0..<9 where row == nil {
                app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.7)).press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.4)))
                row = find(["settings." + part], 0.6)
            }
            guard let row else { wrong("no row for \(part)"); tree("no-row-\(part)"); for _ in 0..<5 { app.swipeDown(velocity: .fast) }; continue }
            row.tap()
            shot("s-\(part)", after: 0.9)
            if !pad { back() }
        }
        link("prism://settings/diagnostics")
        shot("s-diagnostics", after: 5)
    }

    /// Sharing a page from Safari into Prism, which isn't running: it opens and downloads by itself.
    func test5Share() {
        #if ISIM
        say("isim has no Safari to share from")
        #else
        app.terminate()
        let safari = XCUIApplication(bundleIdentifier: "com.apple.mobilesafari")
        safari.launch()
        pause(3)
        guard let bar = find(["Address", "TabBarItemTitle", "URL"], 8, in: safari) else { tree("safari", of: safari); return wrong("Safari has no address bar") }
        bar.tap()
        pause(1.5)
        safari.typeText(Self.video + "?walk=share\n")
        pause(7)
        // The hint of a new Safari lies over its buttons.
        if let hint = find(["Close", "PopoverDismissRegion"], 2, in: safari) { hint.tap(); pause(1) }
        var open = false
        for name in ["ShareButton", "Share", "Share…"] where !open { if let b = find([name], 1.5, in: safari) { b.tap(); open = true } }
        if !open, let more = find(["MoreMenuButton", "More", "Page Menu", "PageFormatMenuButton"], 3, in: safari) {
            more.tap()
            pause(1.5)
            tree("safari-menu", of: safari)
            for name in ["ShareButton", "Share", "Share…"] where !open { if let b = find([name], 2, in: safari) { b.tap(); open = true } }
        }
        pause(3)
        picture("sheet")
        guard let prism = find(["Prism"], 6, in: safari) else { tree("sheet", of: safari); return wrong("Prism isn't in the sheet of sharing (sheet open: \(open))") }
        prism.tap()
        pause(1.5)
        picture("shared")
        for _ in 0..<8 where app.state != .runningForeground { answerSystem(); pause(1) }
        let itself = app.state == .runningForeground
        say(itself ? "SHARED, Prism opened by itself" : "SHARED, but Prism had to be opened")
        if !itself { XCTFail("the Share extension didn't open Prism"); app.activate() }
        shot("after", after: 3)
        tap("tab.downloads", secs: 5)
        if !sees("Big_Buck", "Big Buck", secs: 20, like: true) { wrong("what was shared isn't in the list"); tree("share-lost") }
        shot("in-the-list", after: 1)
        #endif
    }

    /// Three links in a row with the panel open, then the next one 3 s after "Download". Each has to
    /// come, and the panel must never be stuck.
    func test6Links() {
        let links = (1...3).map { "https://proof.ovh.net/files/1Mb.dat?walk=\($0)" }
        for l in links { link(add(l)); pause(0.7) }
        if !sees("add.url", secs: 5) { wrong("the panel for a new download isn't there") }
        shot("three", after: 2)
        #if !ISIM // which doesn't say what a field holds until it is written in
        let last = app.descendants(matching: .any).matching(NSPredicate(format: "value CONTAINS %@", "walk=3")).firstMatch
        if !last.exists { wrong("the last link isn't in the panel"); tree("three") }
        #endif
        tap("add.download", secs: 10)
        shot("first", after: 0.5)
        pause(2.5)
        link(add("https://proof.ovh.net/files/1Mb.dat?walk=4"))
        if !sees("add.url", secs: 6) { wrong("the next link didn't open the panel"); tree("no-panel") }
        shot("second", after: 2)
        tap("add.download", secs: 10)
        shot("second-begins", after: 1)
        // A magnet, a video and a question about mobile data take the same way.
        for (n, l) in ["magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c&dn=Big+Buck+Bunny", Self.video + "?walk=6"].enumerated() {
            link(add(l))
            shot("way-\(n)", after: 4)
            if !sees("add.download", secs: 10) { wrong("no button to download for \(n)"); tree("way-\(n)") }
        }
        tap("add.download", secs: 6)
        shot("last", after: 2)
        tap("tab.downloads", secs: 5)
        shot("list", after: 1)
    }

    /// The same screens as others see them: on its side, light, without glass, with the largest letters.
    func test7Looks() {
        func round(_ what: String) {
            for tab in ["downloads", "files", "browser"] { tap("tab." + tab, secs: 5); shot("\(what)-\(tab)", after: 0.8) }
            link(add(Self.small))
            shot("\(what)-add", after: 2)
            // Down, or its cross: away without adding.
            app.swipeDown(velocity: .fast)
            if let no = find(["Zavřít", "Zahodit"], 1) { no.tap() }
            link("prism://settings/appearance")
            shot("\(what)-appearance", after: 1)
        }
        XCUIDevice.shared.orientation = .landscapeLeft
        pause(1.5)
        round("side")
        XCUIDevice.shared.orientation = .portrait
        XCUIDevice.shared.appearance = .light
        pause(1)
        round("light")
        XCUIDevice.shared.appearance = .dark
        // "Liquid glass" in Appearance: off, a look around, and on again.
        func glass() {
            link("prism://settings/appearance")
            var row = find(["Tekuté sklo"], 2, like: true)
            for _ in 0..<3 where row == nil { app.swipeUp(); row = find(["Tekuté sklo"], 1, like: true) }
            row?.tap()
            pause(1)
        }
        glass()
        round("solid")
        glass()
        app.terminate()
        start("cs", ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXXXL"])
        round("large")
    }

    /// A notification that a file is done, tapped while Prism sleeps and again when it is closed: it
    /// leads to the download. The answer to that tap once came on another thread and ended the app.
    func test7Notice() {
        #if ISIM
        say("isim has no notifications to tap")
        #else
        app.terminate()
        // Prism asks only once; this makes it the first time again.
        start("cs", ["-askedNotifications", "NO"])
        offer(Self.small + "?walk=ask")
        tap("add.download", secs: 12)
        if tap("Povolit oznámení", secs: 25) {
            pause(1.5)
            for word in ["Allow", "Povolit"] { if let b = find([word], 2, in: system) { b.tap(); break } }
            shot("allowed", after: 1)
        }
        for (n, closed) in [false, true].enumerated() {
            let file = "10Mb.dat?walk=notice\(n)"
            offer("https://proof.ovh.net/files/" + file)
            tap("add.download", secs: 12)
            pause(0.5)
            XCUIDevice.shared.press(.home)
            let note = system.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] %@ AND label CONTAINS[c] %@", "Stahování", "10Mb")).firstMatch
            guard note.waitForExistence(timeout: 40) else {
                wrong("no notification says that the file is done")
                tree("no-note", of: system)
                app.activate()
                continue
            }
            picture("note-\(n)")
            if closed {
                app.terminate()
                pause(6)
                let top = system.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.01))
                top.press(forDuration: 0.1, thenDragTo: system.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.8)))
                pause(1.5)
                picture("note-center")
            }
            if note.exists { note.tap() } else { wrong("the notification is gone"); tree("note-gone", of: system) }
            if !app.wait(for: .runningForeground, timeout: 15) { wrong("a tap on the notification doesn't open Prism"); app.activate() }
            shot("from-note-\(n)", after: 4)
            if !sees("detail.main", secs: 5) { wrong("the notification doesn't lead to its download"); tree("note-\(n)") }
            app.swipeDown(velocity: .fast)
        }
        #endif
    }

    /// The app ends for real, in four ways, and the next start says so in Diagnostics.
    /// Only the simulator's build knows these arguments (App/Ends.swift).
    func test8Ends() {
        #if ISIM
        say("isim has no ends on purpose (App/Ends.swift)")
        #else
        let options = XCTExpectedFailure.Options()
        options.isStrict = false
        for how in ["trap", "stack", "exception", "thread"] {
            XCTExpectFailure("ended on purpose", options: options) {
                start("cs", ["-prismEnds", how])
                if !app.wait(for: .notRunning, timeout: 25) { say("STILL RUNS \(how)") }
            }
            start()
            link("prism://settings/diagnostics")
            pause(2)
            var line = find(["Prism neočekávaně skončil", "Prism minule neočekávaně skončil"], 4, like: true)
            for _ in 0..<4 where line == nil { app.swipeUp(); line = find(["Prism neočekávaně skončil", "Prism minule neočekávaně skončil"], 1, like: true) }
            guard let line else { wrong("Diagnostics doesn't know about the end by \(how)"); tree("ends-\(how)"); continue }
            line.tap()
            shot("ends-\(how)", after: 1)
            let text = app.staticTexts.allElementsBoundByIndex.map(\.label).first { $0.contains("Last steps:") } ?? ""
            say("DIAGNOSTICS \(how): \(text.replacingOccurrences(of: "\n", with: " / ").prefix(1500))")
            if text.contains("example.com") { wrong("an address got into Diagnostics") }
        }
        #endif
    }
}
