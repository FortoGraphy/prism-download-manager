package app.prism.mobile.format

import androidx.compose.runtime.Composable
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Progress
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.i18n.tk

// "Trying again in 12 s" goes down by itself: the core says only once when the next try comes.

private val AGAIN = tk("Trying again in {secs} s")
private val TRYING = tk("Connecting")
private val WAITS = tk("Retrying")

/** The core never waits longer, in seconds; more is left only after somebody changed the clock. */
private const val LONGEST = 300L

private val Progress.counts get() = status == Status.RETRYING && detail?.key == AGAIN

/** It as it reads [now]: with the seconds that are left, or that it is being tried. */
internal fun Progress.at(now: Long): Progress {
    val said = detail.takeIf { counts } ?: return this
    val next = nextTryAt
    // No try takes this long: somebody moved the clock on, and the wait goes on by its own.
    if (next != null && now - next > LONGEST * 1000) return steady()
    if (next == null || next <= now) return copy(detail = Problem.plain(TRYING))
    // By whole seconds of the clock, so that every step of it takes just one.
    val left = (next - now / 1000 * 1000) / 1000
    return if (left > LONGEST) this else copy(detail = said.copy(args = said.args + ("secs" to left.coerceAtLeast(1).toString())))
}

/** It without the seconds, for a screen reader: it would read every one of them. */
internal fun Progress.steady(): Progress = if (counts) copy(detail = Problem.plain(WAITS)) else this

/** [p] as it reads now. It is drawn again every second only while it counts and is on the screen. */
@Composable
internal fun counted(p: Progress?): Progress? {
    if (p?.counts != true) return p
    val now = System.currentTimeMillis()
    if ((p.nextTryAt ?: 0) > now) LocalApp.current.second.collectAsStateWithLifecycle().value
    return p.at(now)
}
