package app.prism.mobile.feature.files

import androidx.compose.runtime.Immutable
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor

/** A part of a video in seconds: whole ones, only the end of the video itself may be a fraction. */
@Immutable
internal data class Part(val start: Double, val end: Double) {
    val length get() = end - start

    /** As long as its two clocks say: a video of 29.97 s reads 0:30, so all of it is 30 s. */
    val shown: Long get() = Math.round(end) - Math.round(start)
}

/** What a finger or the plus and minus move. */
internal enum class Edge { Start, End, Whole }

/** How a part can stand in a video of [length] seconds: at least a second of it, at most [longest]. */
internal class PartRule(val length: Double, val longest: Double) {
    private val least = minOf(1.0, length)

    /** All of it fits; a hair over the limit counts as the limit, the same as in the core. */
    val fits = length <= longest + HAIR

    /** All of a short video, the beginning of a longer one. */
    val first: Part = if (fits) Part(0.0, minOf(length, longest)) else Part(0.0, minOf(FIRST, longest))

    /** As long as a part can be, though the video goes on. */
    fun full(p: Part): Boolean = !fits && p.shown >= longest

    fun move(p: Part, edge: Edge, to: Double): Part = when (edge) {
        Edge.Start -> start(p, to)
        Edge.End -> end(p, to)
        Edge.Whole -> whole(p, to)
    }

    fun step(p: Part, edge: Edge, by: Int): Part = when (edge) {
        Edge.End -> end(p, Math.round(p.end).toDouble() + by)
        else -> move(p, edge, p.start + by)
    }

    /** The other end stays, only a part that got too long pulls it along. */
    private fun start(p: Part, to: Double): Part {
        val s = Math.round(to).toDouble().coerceIn(0.0, floor(p.end - least).coerceAtLeast(0.0))
        return Part(s, if (p.end - s > longest) s + longest else p.end)
    }

    private fun end(p: Part, to: Double): Part {
        val last = Math.round(to) >= Math.round(length)
        val e = (if (last) length else Math.round(to).toDouble()).coerceAtLeast(minOf(p.start + least, length))
        val over = e - p.start - longest
        return if (over <= 0) Part(p.start, e) else if (fits) Part(p.start, p.start + longest) else Part(ceil(e - longest), e)
    }

    /** All of the part to where it begins at [to], as long as it is. */
    private fun whole(p: Part, to: Double): Part {
        val long = ceil(p.length - 0.001).coerceAtMost(longest)
        val most = minOf(ceil(length) - long, floor(length - least)).coerceAtLeast(0.0)
        val s = Math.round(to).toDouble().coerceIn(0.0, most)
        return Part(s, minOf(s + long, length))
    }

    companion object {
        /** So much of a longer video to begin with. */
        const val FIRST = 10.0
        private const val HAIR = 0.5
    }
}

/** Where a window is drawn on the strip, in dp. */
@Immutable
internal data class Span(val left: Float, val right: Float)

/**
 * Where a part stands on a strip of pictures [wide] dp long. In a long film a few seconds would be
 * thinner than a hair and a minute would look the same as they do, so the window has at least
 * [NARROW] for the first second and [GROW] for each more: how long it is can always be seen.
 */
internal class PartStrip(private val rule: PartRule, private val wide: Float) {
    /** One second of the video on the strip. */
    private val scale = (wide / rule.length).toFloat()
    private val most = minOf(rule.longest, rule.length)
    private val widest = size(most)

    private fun size(seconds: Double) = maxOf(seconds * scale, NARROW + (seconds - 1) * GROW).toFloat().coerceIn(minOf(NARROW, wide), wide)

    /** One second at the end of the longest window: so fast it is pulled along. */
    private val pull = if (scale * most >= NARROW + (most - 1) * GROW) scale else GROW

    private fun reach(seconds: Double) = if (seconds <= most) size(seconds) else widest + ((seconds - most) * pull).toFloat()

    /** The other way round: how many seconds a window of this width has. */
    private fun seconds(width: Float): Double =
        if (width > widest) most + (width - widest) / pull else minOf(width / scale, (width - NARROW) / GROW + 1).toDouble()

    fun left(p: Part): Float {
        val room = rule.length - p.length
        return if (room <= 0) 0f else (p.start / room).toFloat().coerceIn(0f, 1f) * (wide - size(p.length))
    }

    fun right(p: Part): Float = left(p) + size(p.length)

    fun span(p: Part) = Span(left(p), right(p))

    /** Which second [p] begins at when the left side of its window is at [x]. */
    fun startAt(p: Part, x: Float): Double {
        val room = wide - size(p.length)
        return if (room <= 0) 0.0 else (x / room).coerceIn(0f, 1f) * (rule.length - p.length)
    }

    // ----- held by a finger ---------------------------------------------------------------------

    /** How long the part gets when the side [edge] of [from] is held at [x]; the other side stays where it is drawn. */
    private fun long(from: Part, edge: Edge, x: Float): Double {
        val room = if (edge == Edge.Start) from.end else rule.length - from.start
        val width = if (edge == Edge.Start) right(from) - x else x - left(from)
        return seconds(width).coerceIn(minOf(1.0, room), room)
    }

    /** What is chosen when [edge] of [from] is held at [x]; of the whole window its left side. */
    fun held(from: Part, edge: Edge, x: Float): Part = rule.move(
        from, edge,
        when (edge) {
            Edge.Start -> from.end - long(from, edge, x)
            Edge.End -> from.start + long(from, edge, x)
            Edge.Whole -> startAt(from, x)
        },
    )

    /**
     * Where it is drawn then: the side under the finger, not at the nearest second. Over the
     * longest part the window goes along whole; at the end of the strip it pushes its other side.
     */
    fun drawn(from: Part, edge: Edge, x: Float): Span {
        if (edge == Edge.Whole) return (right(from) - left(from)).let { w -> x.coerceIn(0f, wide - w).let { Span(it, it + w) } }
        val reach = reach(long(from, edge, x))
        val width = minOf(reach, widest)
        val left = if (edge == Edge.Start) right(from) - reach else left(from) + reach - width
        return left.coerceIn(0f, wide - width).let { Span(it, it + width) }
    }

    /**
     * What is taken at [x]. Between the handles it is the window: a handle has its [TOUCH] from
     * itself outwards, and a little of it inside only where enough stays to move the window.
     */
    fun at(p: Part, x: Float): Edge? {
        val (l, r) = span(p)
        val inside = ((r - l - TOUCH) / 2).coerceIn(0f, INSIDE)
        return when {
            x < l + inside - TOUCH || x > r - inside + TOUCH -> null
            x < l + inside -> Edge.Start
            x > r - inside -> Edge.End
            else -> Edge.Whole
        }
    }

    companion object {
        const val NARROW = 28f
        const val GROW = 1.5f
        const val TOUCH = 48f

        /** At the edge of the panel a handle has only 34 dp beside the window: with this it has all of [TOUCH]. */
        private const val INSIDE = 14f
    }
}

/**
 * Whether a finger that moved by so much goes sideways: that moves the window. `false`: up or
 * down, that is for the panel to scroll. `null`: it is still a tap.
 */
internal fun sideways(x: Float, y: Float, slop: Float): Boolean? = if (maxOf(abs(x), abs(y)) <= slop) null else abs(x) > abs(y)
