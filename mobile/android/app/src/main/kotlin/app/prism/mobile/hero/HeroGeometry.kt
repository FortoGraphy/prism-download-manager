package app.prism.mobile.hero

import kotlin.math.max

/**
 * Where the prism and its beams lie, in dp for a width of 390, as in the design.
 * The whole drawing is [WIDTH] wide; a wider place centres it.
 */
internal object HeroGeometry {
    const val WIDTH = 390f

    /** The drawing starts this far below the top of the design's screen. */
    const val TOP = 106f
    const val PX = 124f
    const val PY = 180f - TOP
    const val PS = 86f
    const val X0 = 62f
    const val X1 = 318f
    const val FIRST = 336f - TOP
    const val STEP = 88f

    /** The top of the total speed. */
    const val SPEED = 66f

    /** The top and the bottom left corner of the prism: beams leave its left side between them. */
    const val TOP_X = PX
    const val TOP_Y = PY - PS * 0.56f
    const val LEFT_X = PX - PS * 0.62f
    const val LEFT_Y = PY + PS * 0.5f

    const val IDLE_HEIGHT = 150f

    /** Height of the drawing for [rows] running downloads. */
    fun height(rows: Int): Float = if (rows == 0) IDLE_HEIGHT else FIRST + STEP * (rows - 1) + 30f

    /** The vertical part of beam [i]; each next one goes further left. */
    fun lane(i: Int): Float = X0 - 14f - i * 7f

    /** The middle of the bar of row [i]. */
    fun y(i: Int): Float = FIRST + STEP * i

    /** How far down the prism's side beam [i] of [n] leaves, 0–1. */
    fun k(i: Int, n: Int): Float = 0.16f + 0.66f * (i + 0.5f) / max(n, 1)

    fun startX(i: Int, n: Int): Float = TOP_X + (LEFT_X - TOP_X) * (0.95f - k(i, n) * 0.8f)
    fun startY(i: Int, n: Int): Float = TOP_Y + (LEFT_Y - TOP_Y) * (0.95f - k(i, n) * 0.8f)

    /** Width of a beam by its speed, 3–6. */
    fun width(bytesPerSecond: Float): Float = (2.6f + bytesPerSecond / 5_000_000f).coerceIn(3f, 6f)

    /** Seconds the light needs for one [DASH] of the beam: faster download, faster light. */
    fun flowSeconds(bytesPerSecond: Float): Float = max(1.1f, 3.4f - bytesPerSecond / 8_000_000f)

    const val DASH = 72f
}
