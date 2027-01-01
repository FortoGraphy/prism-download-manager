package app.prism.mobile.nav

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateList
import androidx.compose.runtime.staticCompositionLocalOf
import app.prism.mobile.i18n.tk

/** The places in the bar, in its order. */
enum class Tab(val route: String, val label: String, val icon: String, val tag: String) {
    Downloads("downloads", tk("Downloads"), "download", "tab.downloads"),
    Files("files", tk("Files"), "folder", "tab.files"),
    Browser("browser", tk("Browser"), "globe", "tab.browser"),
    Send("send", tk("Prism Send"), "send", "tab.send"),
}

/**
 * Where to go: the name a feature registered in [Screens] and small string arguments (ids, an
 * address). Everything here survives the end of the process, so no objects.
 */
@Immutable
data class Route(val name: String, val args: Map<String, String> = emptyMap()) {
    constructor(name: String, vararg args: Pair<String, String?>) :
        this(name, args.mapNotNull { (k, v) -> v?.let { k to it } }.toMap())

    operator fun get(key: String): String? = args[key]
}

/** One opened screen. Its [id] keys the screen's saved state and view model. */
@Immutable
data class Entry(val id: Long, val route: Route)

/**
 * The only navigation state of the app: the tab, what is opened in each tab, and the sheets over
 * it. It is saved with the activity, so rotation, folding and the end of the process keep it.
 */
@Stable
class Nav internal constructor(private val screens: Screens) {
    var tab by mutableStateOf(Tab.Downloads)
        private set
    private val stacks: Map<Tab, SnapshotStateList<Entry>> = Tab.entries.associateWith { mutableStateListOf() }
    private val open: SnapshotStateList<Entry> = mutableStateListOf()
    private val away: SnapshotStateList<Entry> = mutableStateListOf()
    private val wishes = mutableStateMapOf<Tab, Route>()
    private var next = 1L

    /** A wide window shows a list and its detail side by side; set by the shell. */
    var twoPane by mutableStateOf(false)
        internal set

    /** How many screens cover the whole window right now (a video over the whole screen): then neither the bar nor the rail shows. */
    var covers by mutableIntStateOf(0)

    /** Things are being chosen in a list: its own bar stands over the main one, and nothing else comes there. */
    var picking by mutableIntStateOf(0)

    /** Goes up when the tab one stands in was tapped on its first screen: that screen goes to its beginning. */
    var again by mutableIntStateOf(0)
        private set

    /** Goes up each time the browser is opened by its tab: its main page then begins anew. */
    var visits by mutableIntStateOf(0)
        private set

    /** Prism Tube, or a video in it, as it was when the user went away from it: the browser's main page leads back there. */
    val aside: Entry? get() = away.lastOrNull()

    fun backAside() {
        val was = away.toList()
        away.clear()
        open.clear()
        tab = Tab.Browser
        stacks.getValue(tab).apply {
            clear()
            addAll(was)
        }
    }

    /** The opened screens of this tab, its first screen included. */
    fun stack(of: Tab = tab): List<Entry> = listOf(root(of)) + stacks.getValue(of)

    /** Sheets from the lowest. A detail is a sheet only on a narrow window. */
    val sheets: List<Entry> get() = open

    val top: Entry get() = stacks.getValue(tab).lastOrNull() ?: root(tab)

    /** Whether there is such a screen in this version of the app. */
    fun has(name: String): Boolean = screens.has(name)

    internal fun root(of: Tab) = Entry(-1L - of.ordinal, Route(of.route))

    /** Opens a screen or a sheet; what it is, its registration says. The same one isn't opened twice. */
    fun open(route: Route) {
        // Prism Tube opened by a link belongs to the browser, wherever the user was.
        screens[route.name].tab?.takeIf { it != tab && Tab.entries.none { t -> t.route == route.name } }?.let {
            open.clear()
            show(it)
        }
        val asSheet = isSheet(route)
        if (!asSheet && tab == Tab.Browser && route.name.startsWith(TUBE)) {
            // A video that plays on: to its page as it was.
            if (aside?.route == route) return backAside()
            // Opened anew: the old way back into it is over.
            away.clear()
        }
        val list = if (asSheet) open else stacks.getValue(tab)
        if ((list.lastOrNull() ?: if (asSheet) null else root(tab))?.route == route) return
        Tab.entries.firstOrNull { it.route == route.name }?.let {
            if (route.args.isEmpty()) return open(it)
            // Its first screen does it, so nothing may stay open over that one.
            wishes[it] = route
            home(it)
            return
        }
        if (!asSheet) open.clear()
        val entry = Entry(next++, route)
        if (!asSheet && screens[route.name].kind == Kind.Detail) {
            // Beside a list there is one place: whatever stood there goes.
            val at = left()?.let(stack()::indexOf) ?: 0
            while (list.size > at) list.removeLast2()
            list += entry
        } else if (asSheet && list.lastOrNull()?.route?.name == route.name) {
            // A second link while "Add" is open takes the place of the first: under it an old sheet would wait.
            list[list.lastIndex] = entry
        } else {
            list += entry
        }
    }

    fun open(name: String, vararg args: Pair<String, String?>) = open(Route(name, *args))

    /** [open] for what comes from outside the app: a screen this version doesn't have is passed over. */
    fun visit(route: Route) {
        // A notification leads to the list itself, not to what was open over it.
        if (route == Route(Tab.Downloads.route)) home(Tab.Downloads)
        else if (has(route.name)) open(route)
    }

    /** Shows a detail if there is room for it beside its list. Whoever looks at something else isn't disturbed. */
    fun openBeside(route: Route) {
        if (!isSheet(route)) open(route)
    }

    /** Closes a screen wherever it is open. */
    fun leave(name: String) {
        for (list in stacks.values + listOf(open, away)) list.removeAll { it.route.name == name }
    }

    /** Turns the top sheet (or screen) into another: "Add" becomes the file it found. */
    fun replace(route: Route) {
        val list = if (open.isNotEmpty()) open else stacks.getValue(tab)
        if (list.isEmpty() || isSheet(route) != (list === open)) return open(route)
        list[list.lastIndex] = Entry(next++, route)
    }

    /**
     * Goes to a tab; pressed again on the same tab it goes to the tab's first screen. The browser
     * always opens with that one: a page from before, or Prism Tube, came as a surprise there.
     */
    fun tap(to: Tab) {
        open(to)
        introduce(to)
    }

    /** Whether this tab still has to say what it is for; asked only when its first screen stands there. */
    internal var introduces: (Tab) -> Boolean = { false }

    /** Only for who tapped the tab: a link, a shared file or a notification want something done and not a guide. */
    private fun introduce(to: Tab) {
        if (tab == to && open.isEmpty() && stacks.getValue(to).isEmpty() && introduces(to)) open(Route(INTRO, "of" to to.name))
    }

    /** [tap] for the app itself. */
    fun open(to: Tab) {
        val first = to == tab && open.isEmpty() && stacks.getValue(to).isEmpty()
        open.clear()
        if (to == Tab.Browser) main()
        if (first) again++ else if (to == tab) stacks.getValue(to).clear() else show(to)
    }

    private fun main() {
        val opened = stacks.getValue(Tab.Browser)
        val last = opened.indexOfLast { it.route.name.startsWith(TUBE) }
        if (last >= 0) {
            away.clear()
            away.addAll(opened.take(last + 1))
        }
        opened.clear()
        visits++
    }

    /**
     * A tab in the rail of a wide window. Settings have a place of their own there: they go away,
     * and what they covered shows again.
     */
    fun place(to: Tab) {
        val settings = stacks.getValue(to).firstOrNull { it.route.name == SETTINGS }
        if (settings != null) close(settings)
        if (settings == null || to != tab) open(to)
        introduce(to)
    }

    /** Settings in the rail: never opened twice, tapped again they go to their beginning. */
    fun settings() {
        val opened = stacks.getValue(tab)
        val at = opened.indexOfFirst { it.route.name == SETTINGS }
        if (at < 0) return open(SETTINGS)
        open.clear()
        while (opened.size > at + 1) opened.removeLast2()
    }

    /** To the first screen of a tab, whatever was opened over it. */
    fun home(to: Tab) {
        open.clear()
        if (to == Tab.Browser) main()
        stacks.getValue(to).clear()
        tab = to
    }

    private fun show(to: Tab) {
        tab = to
        // Opened here while the window was wide: now it belongs in a sheet.
        if (!twoPane) lift(stacks.getValue(to), open)
    }

    /**
     * What the first screen of a tab was asked for from elsewhere, e.g. the address the browser
     * should open. The screen does it and calls [granted].
     */
    fun wish(of: Tab): Route? = wishes[of]

    fun granted(of: Tab) {
        wishes.remove(of)
    }

    /** One step back in this tab, never into another one; `false` when only leaving the app is left. */
    fun back(): Boolean = when {
        open.isNotEmpty() -> { open.removeAt(open.lastIndex); true }
        stacks.getValue(tab).isNotEmpty() -> { stacks.getValue(tab).removeLast2(); true }
        else -> false
    }

    /** Closes this screen or sheet wherever it is, with everything above it. */
    fun close(entry: Entry) {
        for (list in stacks.values + listOf(open)) {
            val at = list.indexOfFirst { it.id == entry.id }
            if (at >= 0) while (list.size > at) list.removeLast2()
        }
    }

    fun closeSheets() = open.clear()

    /**
     * The list that stands on the left of a wide window under everything in [of], or `null` when
     * what is on top has the window for itself.
     */
    internal fun left(of: List<Entry> = stack()): Entry? =
        if (!twoPane || screens[of.last().route.name].kind.whole) null else of.lastOrNull { screens[it.route.name].kind == Kind.List }

    /**
     * What stands beside this list on a wide window: the last thing opened from it. The second
     * column draws this and the list lights the row of this, so they can never be about two things.
     */
    fun beside(list: Entry): Entry? {
        if (!twoPane) return null
        val over = Tab.entries.firstNotNullOfOrNull { of -> stack(of).let { s -> s.indexOf(list).takeIf { it >= 0 }?.let { s.drop(it + 1) } } } ?: return null
        return over.takeWhile { screens[it.route.name].kind != Kind.List }.lastOrNull { !screens[it.route.name].kind.whole }
    }

    /** A detail stands beside its own list and nowhere else: over a film or a page it is a sheet, as on a phone. */
    private fun isSheet(route: Route) = screens[route.name].let { s ->
        when (s.kind) {
            Kind.Sheet -> true
            Kind.Detail -> left().let { it == null || it.route.name !in s.list.orEmpty() }
            else -> false
        }
    }

    /** The window grew or shrank: details move between the sheets and the second column. */
    internal fun arrange(wide: Boolean) {
        if (twoPane == wide) return
        twoPane = wide
        val stack = stacks.getValue(tab)
        if (!wide) lift(stack, open)
        else if (open.any { screens[it.route.name].kind == Kind.Detail && !isSheet(it.route) }) lift(open, stack)
    }

    private fun lift(from: SnapshotStateList<Entry>, to: SnapshotStateList<Entry>) {
        val details = from.filter { screens[it.route.name].kind == Kind.Detail }
        // A screen opened over a detail closes it on a narrow window: it must not jump over that screen now.
        val shown = from.takeLastWhile { it in details }
        from.removeAll(details)
        // Under the sheets that are open already, over the screens of a tab.
        if (to === open) to.addAll(0, shown) else to.addAll(details)
    }

    /** All entries that still exist; the state of others is thrown away. */
    internal val alive: Set<Long>
        get() = buildSet {
            Tab.entries.forEach { add(root(it).id) }
            stacks.values.forEach { s -> s.forEach { add(it.id) } }
            away.forEach { add(it.id) }
            open.forEach { add(it.id) }
        }

    // removeLast() of a list is a method of Java 21 that Android 14 and older don't have.
    private fun SnapshotStateList<Entry>.removeLast2() = removeAt(lastIndex)

    companion object {
        /** Everything as one flat list of texts. */
        internal fun saver(screens: Screens) = Saver<Nav, ArrayList<String>>(
            save = { n ->
                arrayListOf(n.tab.name, n.next.toString(), n.twoPane.toString(), n.visits.toString()).apply {
                    fun put(r: Route) {
                        add(r.name)
                        add(r.args.size.toString())
                        for ((k, v) in r.args) {
                            add(k)
                            add(v)
                        }
                    }
                    for (list in Tab.entries.map(n.stacks::getValue) + listOf(n.open, n.away)) {
                        add(list.size.toString())
                        for (e in list) {
                            add(e.id.toString())
                            put(e.route)
                        }
                    }
                    for (r in n.wishes.values) put(r)
                }
            },
            // What an older version of the app saved may be different: then the app starts at home.
            restore = { flat -> runCatching { read(flat, screens) }.getOrElse { Nav(screens) } },
        )

        private fun read(flat: List<String>, screens: Screens): Nav {
            val i = flat.iterator()
            fun route() = Route(i.next(), buildMap { repeat(i.next().toInt()) { put(i.next(), i.next()) } })
            return Nav(screens).apply {
                val was = i.next()
                tab = Tab.entries.firstOrNull { it.name == was } ?: Tab.Downloads
                next = i.next().toLong()
                twoPane = i.next().toBoolean()
                visits = i.next().toInt()
                for (list in Tab.entries.map(stacks::getValue) + listOf(open, away)) {
                    repeat(i.next().toInt()) {
                        val entry = Entry(i.next().toLong(), route())
                        // A screen that an update of the app removed isn't opened again.
                        if (screens.has(entry.route.name)) list += entry
                    }
                }
                while (i.hasNext()) route().let { r -> Tab.entries.firstOrNull { it.route == r.name }?.let { wishes[it] = r } }
            }
        }
    }
}

/** The one screen that isn't in the bar but has its place in the rail. */
internal const val SETTINGS = "settings"

/** What a tab is for; `of` is its name. */
internal const val INTRO = "intro"

/** How the names of all screens of Prism Tube begin. */
private const val TUBE = "tube"

val LocalNav = staticCompositionLocalOf<Nav> { error("no navigation here") }

/** While it is drawn, the screen has the whole window: no bar and no rail. */
@Composable
fun WholeWindow() {
    val nav = LocalNav.current
    DisposableEffect(nav) {
        nav.covers++
        onDispose { nav.covers-- }
    }
}

/** While [on], the screen's own bar of the selection stands over the main bar. */
@Composable
fun Picking(on: Boolean) {
    val nav = LocalNav.current
    if (on) DisposableEffect(nav) {
        nav.picking++
        onDispose { nav.picking-- }
    }
}

/** The screen being drawn, for `nav.close(LocalEntry.current)`. */
val LocalEntry = staticCompositionLocalOf<Entry> { error("not inside a screen") }
