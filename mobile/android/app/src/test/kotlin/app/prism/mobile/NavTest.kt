package app.prism.mobile

import androidx.compose.runtime.saveable.SaverScope
import app.prism.mobile.nav.Kind
import app.prism.mobile.nav.Nav
import app.prism.mobile.nav.Route
import app.prism.mobile.nav.Screens
import app.prism.mobile.nav.Tab
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NavTest {
    private val screens = Screens().apply {
        for (t in Tab.entries) add(t.route, Kind.List) {}
        add("settings", Kind.List) {}
        add("page", Kind.Page) {}
        add("all", Kind.List, Tab.Downloads) {}
        add("item", Kind.Detail, list = setOf("downloads", "all")) {}
        add("film", Kind.Stage) {}
        add("add", Kind.Sheet) {}
        add("tube", Kind.Page, Tab.Browser) {}
        add("tube.video", Kind.Stage, Tab.Browser) {}
        add("browser.page", Kind.Page, Tab.Browser) {}
        add("intro", Kind.Full) {}
    }
    private val nav = Nav(screens)

    @Test fun backOrder() {
        nav.open(Tab.Files)
        nav.open("page")
        nav.open("add")
        assertTrue(nav.back())
        assertEquals("page", nav.top.route.name)
        assertTrue(nav.back())
        assertEquals("files", nav.top.route.name)
        // The first screen of a tab is its beginning: from there Back leaves the app.
        assertFalse(nav.back())
        assertEquals(Tab.Files, nav.tab)
    }

    /** All downloads are a second list of the same tab: the details stand beside the one that is seen. */
    @Test fun detailsStandBesideBothLists() {
        nav.arrange(true)
        nav.open("item", "id" to "a")
        nav.open("all")
        nav.open("item", "id" to "b")
        assertEquals("b", nav.beside(nav.stack().first { it.route.name == "all" })?.route?.get("id"))
        assertEquals("a", shown()?.get("id"))
        assertTrue(nav.back())
        assertEquals("all", nav.top.route.name)
        assertTrue(nav.back())
        assertEquals("a", nav.top.route["id"])
        // From elsewhere its own tab comes with it.
        nav.open(Tab.Files)
        nav.open("all", "shelf" to "Trash")
        assertEquals(Tab.Downloads, nav.tab)
    }

    @Test fun nothingOpensTwice() {
        nav.open("add")
        nav.open("add")
        assertEquals(1, nav.sheets.size)
        nav.open("page")
        nav.open("page")
        assertEquals(0, nav.sheets.size)
        assertEquals(2, nav.stack().size)
    }

    /** Any app can send a link, and a newer or older one may name a screen that isn't here. */
    @Test fun aLinkToAnUnknownScreenDoesNothing() {
        nav.open("page")
        nav.visit(Route("player", "path" to "/a.mp4"))
        assertEquals("page", nav.top.route.name)
        assertEquals(0, nav.sheets.size)
        nav.visit(Route("add", "url" to "https://example.com/"))
        assertEquals("https://example.com/", nav.sheets.single().route["url"])
    }

    /** A link that comes during the first steps: they make way, whatever tab it leads to. */
    @Test fun aScreenCanBeLeftFromAnywhere() {
        nav.open("page")
        nav.leave("page")
        assertEquals("downloads", nav.top.route.name)
        nav.open("page")
        nav.open(Tab.Send)
        nav.leave("page")
        assertEquals(1, nav.stack(Tab.Downloads).size)
        nav.open("add")
        nav.leave("page")
        assertEquals("add", nav.sheets.single().route.name)
    }

    @Test fun tabsKeepTheirScreens() {
        nav.open("page")
        nav.open(Tab.Send)
        nav.open(Tab.Downloads)
        assertEquals("page", nav.top.route.name)
        // Again on the same tab: its first screen.
        nav.open(Tab.Downloads)
        assertEquals("downloads", nav.top.route.name)
    }

    @Test fun detailsMoveWithTheWidth() {
        nav.open("item", "id" to "a")
        assertEquals(1, nav.sheets.size)
        nav.arrange(true)
        assertEquals(0, nav.sheets.size)
        assertEquals("a", nav.top.route["id"])
        // Another row replaces the detail beside the list.
        nav.open("item", "id" to "b")
        assertEquals(2, nav.stack().size)
        nav.arrange(false)
        assertEquals("b", nav.sheets.single().route["id"])
        assertEquals("downloads", nav.top.route.name)
    }

    /** Details beside the list, Settings opened over both, the tablet turned: the old details don't jump over Settings. */
    @Test fun aCoveredDetailDoesNotComeBackAsASheet() {
        nav.arrange(true)
        nav.open("item", "id" to "a")
        nav.open("page")
        nav.arrange(false)
        assertEquals("page", nav.top.route.name)
        assertEquals(0, nav.sheets.size)
        // And back from there is the list, as on a phone.
        assertTrue(nav.back())
        assertEquals("downloads", nav.top.route.name)
        assertEquals(0, nav.sheets.size)
    }

    /** Which row the list lights and what its second column shows: both ask the same function. */
    private fun shown(list: Tab = Tab.Downloads) = nav.beside(nav.root(list))?.route

    /**
     * A film was opened from the details, another app sent a magnet, and it was added: the light
     * followed the taps while the column kept the film, and its Delete deleted the film.
     */
    @Test fun whatStandsBesideTheListIsWhatWasChosenLast() {
        nav.arrange(true)
        nav.open("item", "id" to "film")
        nav.open("film")
        nav.visit(Route("add", "url" to "magnet:?xt=urn:btih:1"))
        nav.close(nav.sheets.single())
        // Whoever looks at a film goes on looking at it.
        nav.openBeside(Route("item", "id" to "new"))
        assertEquals("film", nav.top.route.name)
        assertEquals("film", shown()?.get("id"))
        nav.back()
        for (id in listOf("a", "b", "c")) {
            nav.open("item", "id" to id)
            assertEquals(id, shown()?.get("id"))
            assertEquals(id, nav.top.route["id"])
            assertEquals(2, nav.stack().size)
        }
        nav.openBeside(Route("item", "id" to "new"))
        assertEquals("new", shown()?.get("id"))
    }

    /** Everything that other apps, notifications and shortcuts can open, over everything that may lie over the list. */
    @Test fun nothingFromOutsideParts() {
        val ways = listOf(
            Route("item", "id" to "x"), Route("add", "url" to "https://example.com/"), Route("settings", "at" to "connection"), Route("film", "path" to "/a.mp4"),
            Route("downloads"), Route("files", "path" to "/a"), Route("browser", "url" to "https://example.com/"), Route("send"), Route("page"),
        )
        val over = listOf("film", "settings", "page", "add", "item")
        for (a in over) for (b in over) for (way in ways) for (then in ways) for (width in listOf(true, false)) {
            val nav = Nav(screens)
            nav.arrange(true)
            nav.open("item", "id" to "old")
            nav.open(a, "id" to "a")
            nav.open(b, "id" to "b")
            nav.visit(way)
            nav.openBeside(Route("item", "id" to "added"))
            nav.visit(then)
            if (!width) {
                nav.arrange(false)
                nav.arrange(true)
            }
            val case = "$a, $b, ${way.name}, ${then.name}, $width"
            for (t in Tab.entries) {
                val stack = nav.stack(t)
                // Details stand only beside their own list, one at a time.
                stack.forEachIndexed { i, e -> if (e.route.name == "item") assertEquals(case, "downloads", stack[i - 1].route.name) }
            }
            // What is on the screen in the second column is the last thing opened there.
            nav.left()?.let { l -> if (nav.top != l) assertEquals(case, nav.top, nav.beside(l)) }
            nav.home(Tab.Downloads)
            nav.open("item", "id" to "tapped")
            assertEquals(case, "tapped", nav.beside(nav.root(Tab.Downloads))?.route?.get("id"))
            assertEquals(case, "tapped", nav.top.route["id"])
        }
    }

    /** Over a film or a page the details of a download are a sheet also on a tablet, and Back gives the film. */
    @Test fun detailsOverAPageAreASheet() {
        nav.arrange(true)
        nav.open("film")
        nav.visit(Route("item", "id" to "a"))
        assertEquals("a", nav.sheets.single().route["id"])
        nav.arrange(false)
        nav.arrange(true)
        assertEquals("a", nav.sheets.single().route["id"])
        assertTrue(nav.back())
        assertEquals("film", nav.top.route.name)
        nav.open(Tab.Files)
        nav.open("item", "id" to "a")
        assertEquals("a", nav.sheets.single().route["id"])
    }

    @Test fun survivesTheEndOfTheProcess() {
        nav.open(Tab.Files)
        nav.open("page", "path" to "/a b/\u017elu\u0165")
        nav.open("add", "url" to "https://example.com/?a=1&b=2")
        val saver = Nav.saver(screens)
        val flat = with(saver) { SaverScope { true }.save(nav) }!!
        val back = saver.restore(flat)!!
        assertEquals(nav.stack(), back.stack())
        assertEquals(nav.sheets.toList(), back.sheets.toList())
        assertEquals(Tab.Files, back.tab)
        back.open("page", "path" to "other")
        assertEquals(back.stack().map { it.id }.toSet().size, back.stack().size)
    }

    @Test fun detailsOfOtherTabsBecomeSheetsToo() {
        nav.arrange(true)
        nav.open("item", "id" to "a")
        nav.open(Tab.Files)
        nav.arrange(false)
        assertEquals(0, nav.sheets.size)
        // On the first tab again the detail isn't a whole screen, but a sheet.
        nav.open(Tab.Downloads)
        assertEquals("downloads", nav.top.route.name)
        assertEquals("a", nav.sheets.single().route["id"])
    }

    @Test fun aTabGetsWhatItWasAskedFor() {
        nav.open("files", "url" to "https://example.com/")
        assertEquals(Tab.Files, nav.tab)
        val saver = Nav.saver(screens)
        val back = saver.restore(with(saver) { SaverScope { true }.save(nav) }!!)!!
        for (n in listOf(nav, back)) {
            assertEquals("https://example.com/", n.wish(Tab.Files)?.get("url"))
            n.granted(Tab.Files)
            assertEquals(null, n.wish(Tab.Files))
        }
        // Without anything to do there is no wish.
        nav.open("send")
        assertEquals(null, nav.wish(Tab.Send))
    }

    @Test fun whatAnotherVersionSavedIsNoCrash() {
        val saver = Nav.saver(screens)
        for (old in listOf(emptyList(), listOf("Files"), listOf("Files", "x", "true"), listOf("Files", "3", "true", "1", "7", "page", "9", "a"))) {
            assertEquals("downloads", saver.restore(ArrayList(old))!!.top.route.name)
        }
        val gone = arrayListOf("Files", "3", "false", "0", "0", "1", "7", "removed", "0", "0", "0", "0", "0")
        assertEquals("files", saver.restore(gone)!!.top.route.name)
    }

    /** "Open the page" in a download while the browser shows another page: the wish isn't kept behind it. */
    @Test fun aWishIsSeenAlsoOverAnOpenScreen() {
        nav.open(Tab.Browser)
        nav.open("page")
        nav.open(Tab.Downloads)
        nav.open("item", "id" to "a")
        nav.open("browser", "url" to "https://example.com/")
        assertEquals(Tab.Browser, nav.tab)
        assertEquals("browser", nav.top.route.name)
        assertEquals(0, nav.sheets.size)
        assertEquals("https://example.com/", nav.wish(Tab.Browser)?.get("url"))
    }

    /** The browser opens with its main page: neither the last web page nor Prism Tube comes back by itself. */
    @Test fun theBrowserOpensWithItsMainPage() {
        nav.open(Tab.Browser)
        nav.open("browser.page")
        nav.open("add")
        nav.open(Tab.Send)
        nav.open(Tab.Browser)
        assertEquals("browser", nav.top.route.name)
        assertEquals(0, nav.sheets.size)
        // The web page has its own way back there.
        assertEquals(null, nav.aside)
        val visits = nav.visits
        nav.open("browser.page")
        nav.open(Tab.Browser)
        assertEquals("browser", nav.top.route.name)
        assertEquals(visits + 1, nav.visits)
        // Other tabs stay as they were left.
        nav.open(Tab.Files)
        nav.open("page")
        nav.open(Tab.Browser)
        nav.open(Tab.Files)
        assertEquals("page", nav.top.route.name)
    }

    @Test fun prismTubeWaitsBesideTheMainPage() {
        nav.open(Tab.Browser)
        nav.open("tube")
        nav.open("tube.video", "id" to "a")
        nav.open("settings")
        val was = nav.stack().subList(1, 3)
        nav.open(Tab.Send)
        nav.open(Tab.Browser)
        assertEquals("browser", nav.top.route.name)
        assertEquals("a", nav.aside?.route?.get("id"))
        // Its screens keep their state meanwhile, and it outlives the process.
        assertTrue(nav.alive.containsAll(was.map { it.id }))
        val saver = Nav.saver(screens)
        val back = saver.restore(with(saver) { SaverScope { true }.save(nav) }!!)!!
        assertEquals(nav.visits, back.visits)
        for (n in listOf(nav, back)) {
            // A web page meanwhile changes nothing about it.
            n.open("browser.page")
            n.open(Tab.Files)
            n.open(Tab.Browser)
            n.backAside()
            assertEquals(was, n.stack().drop(1))
            assertEquals(null, n.aside)
        }
    }

    @Test fun prismTubeOpenedAnewForgetsWhereItWas() {
        nav.open("tube")
        nav.open("tube.video", "id" to "a")
        val video = nav.top
        nav.open(Tab.Browser)
        // The same video from the small player: its page as it was.
        nav.open("tube.video", "id" to "a")
        assertEquals(video, nav.top)
        assertEquals(3, nav.stack().size)
        nav.open(Tab.Browser)
        nav.open("tube")
        assertEquals(null, nav.aside)
        assertEquals(2, nav.stack().size)
    }

    @Test fun aSecondLinkTakesThePlaceOfTheFirst() {
        nav.open("add", "url" to "https://example.com/a")
        nav.visit(Route("add", "url" to "https://example.com/b"))
        assertEquals("https://example.com/b", nav.sheets.single().route["url"])
        assertTrue(nav.back())
        assertEquals(0, nav.sheets.size)
    }

    @Test fun aNotificationLeadsToTheListItself() {
        nav.open("settings")
        nav.open(Tab.Files)
        nav.visit(Route("downloads"))
        assertEquals("downloads", nav.top.route.name)
    }

    @Test fun aTapOnTheOpenTabGoesToItsBeginning() {
        nav.open("page")
        nav.open(Tab.Downloads)
        assertEquals(0, nav.again)
        nav.open(Tab.Downloads)
        assertEquals(1, nav.again)
        nav.open(Tab.Files)
        assertEquals(1, nav.again)
    }

    /** The rail of a wide window: Settings lie over a page of the browser and give it back. */
    @Test fun settingsInTheRailAreAPlaceOfTheirOwn() {
        nav.open(Tab.Browser)
        nav.open("page")
        val page = nav.top
        nav.settings()
        nav.open("page", "section" to "network")
        nav.settings()
        assertEquals("settings", nav.top.route.name)
        assertEquals(3, nav.stack().size)
        nav.place(Tab.Browser)
        assertEquals(page, nav.top)
        nav.settings()
        nav.place(Tab.Files)
        nav.place(Tab.Browser)
        assertEquals("browser", nav.top.route.name)
    }

    @Test fun closingTakesWhatIsAbove() {
        nav.open("page", "n" to "1")
        val first = nav.top
        nav.open("page", "n" to "2")
        nav.close(first)
        assertEquals("downloads", nav.top.route.name)
        assertEquals(Route("downloads"), nav.top.route)
    }

    /** What a tab is for comes to who tapped it, once, and over its first screen; Back leads to that one. */
    @Test fun aTappedTabSaysOnceWhatItIsFor() {
        val told = HashSet<Tab>()
        nav.introduces = { it != Tab.Downloads && told.add(it) }
        nav.tap(Tab.Files)
        assertEquals(Route("intro", "of" to "Files"), nav.top.route)
        assertTrue(nav.back())
        assertEquals(Route("files"), nav.top.route)
        nav.tap(Tab.Files)
        nav.tap(Tab.Downloads)
        nav.tap(Tab.Files)
        assertEquals(Route("files"), nav.top.route)
        nav.place(Tab.Send)
        assertEquals("intro", nav.top.route.name)
        nav.tap(Tab.Browser)
        assertEquals(Route("intro", "of" to "Browser"), nav.top.route)
    }

    @Test fun whoComesByALinkIsntTold() {
        val told = HashSet<Tab>()
        nav.introduces = { told.add(it) }
        nav.open("browser", "url" to "https://a.test/")
        nav.visit(Route("files"))
        nav.open("tube")
        nav.open(Tab.Send)
        assertEquals(emptySet<Tab>(), told)
        // Something of the tab is open already: it would come over that.
        nav.open(Tab.Files)
        nav.open("page")
        nav.open(Tab.Downloads)
        nav.tap(Tab.Files)
        assertEquals("page", nav.top.route.name)
        assertEquals(emptySet<Tab>(), told)
        nav.tap(Tab.Files)
        assertEquals("intro", nav.top.route.name)
    }
}
