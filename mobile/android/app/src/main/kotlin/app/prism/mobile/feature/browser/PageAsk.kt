package app.prism.mobile.feature.browser

import androidx.compose.runtime.Stable

/**
 * A question of a page that waits for the user. The page stands still until it's answered, so
 * each one is answered exactly once: also when its tab closes or goes elsewhere.
 */
@Stable
internal sealed class PageAsk {
    /** The site that asks. */
    abstract val host: String

    /** Goes away with the page that asked. */
    open val ofPage: Boolean get() = true
    private var over = false

    /** Answers once; later calls do nothing. */
    protected fun once(block: () -> Unit) {
        if (over) return
        over = true
        // The page may be gone meanwhile.
        runCatching(block)
    }

    /** The user said no, or nobody can answer any more. */
    abstract fun no()

    /** `alert`, `confirm` and `prompt` of the page's script. */
    class Script(override val host: String, val text: String, val kind: Kind, val start: String, val tiring: Boolean, private val answer: (Boolean, String?) -> Unit) : PageAsk() {
        enum class Kind { Alert, Confirm, Prompt }

        fun yes(text: String?) = once { answer(true, text) }

        // An alert has only one way out.
        override fun no() = once { answer(kind == Kind.Alert, null) }
    }

    /** The page has something unsaved. */
    class Leave(override val host: String, private val answer: (Boolean) -> Unit) : PageAsk() {
        fun yes() = once { answer(true) }
        override fun no() = once { answer(false) }
    }

    /** Camera, microphone, location, protected video. */
    class Permit(override val host: String, val what: Set<Site>, private val answer: (Boolean) -> Unit) : PageAsk() {
        fun yes() = once { answer(true) }
        override fun no() = once { answer(false) }
    }

    /** A link of another app. */
    class Outside(override val host: String, val url: String, val target: String, val app: String?, private val answer: () -> Unit) : PageAsk() {
        fun yes() = once(answer)
        override fun no() = once { }
    }

    /** The server wants a name and a password (HTTP sign-in). */
    class SignIn(override val host: String, val realm: String, val again: Boolean, private val answer: (String?, String) -> Unit) : PageAsk() {
        fun yes(user: String, password: String) = once { answer(user, password) }
        override fun no() = once { answer(null, "") }
    }

    /** A link to YouTube, once: in Prism Tube or here. */
    class Tube(val url: String, private val answer: (Boolean) -> Unit) : PageAsk() {
        override val host get() = Addresses.host(url)
        fun choose(tube: Boolean) = once { answer(tube) }
        override fun no() = once { }
    }
}

/** What a site can be let to use. */
internal enum class Site { Camera, Microphone, Location, Protected }
