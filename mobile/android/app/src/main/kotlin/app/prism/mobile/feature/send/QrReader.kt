package app.prism.mobile.feature.send

import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * Finds a QR code in a grey picture and reads it: the three corners by their 1:1:3:1:1 rings, the
 * fourth point by its small square, then the middle of every module through the slant of the
 * picture. No threads and no memory of older pictures; one reader for one camera.
 */
internal class QrReader(private val width: Int, private val height: Int) {
    private class Spot(val x: Float, val y: Float, val module: Float, val seen: Int = 1)
    private class P(val x: Float, val y: Float)

    private val dark = BooleanArray(width * height)
    private val spots = ArrayList<Spot>()

    /** [luma] row by row, [stride] bytes each. */
    fun read(luma: ByteArray, stride: Int = width): String? {
        split(luma, stride)
        spots.clear()
        rows()
        val c = corners() ?: return null
        return decode(c)
    }

    private fun at(x: Int, y: Int) = x in 0 until width && y in 0 until height && dark[y * width + x]

    /** Dark or light, against the light around: a shadow over half of the code doesn't matter. */
    private fun split(luma: ByteArray, stride: Int) {
        val cols = (width + CELL - 1) / CELL
        val lines = (height + CELL - 1) / CELL
        val level = IntArray(cols * lines)
        for (cy in 0 until lines) for (cx in 0 until cols) {
            val x0 = min(cx * CELL, width - CELL)
            val y0 = min(cy * CELL, height - CELL)
            var sum = 0
            var low = 255
            var high = 0
            for (y in y0 until y0 + CELL) for (x in x0 until x0 + CELL) {
                val v = luma[y * stride + x].toInt() and 255
                sum += v
                if (v < low) low = v
                if (v > high) high = v
            }
            // One colour only: as dark as its neighbours say, or light when there are none.
            level[cy * cols + cx] = if (high - low > 24) sum / (CELL * CELL) else {
                val near = if (cx > 0 && cy > 0) (level[(cy - 1) * cols + cx] + 2 * level[cy * cols + cx - 1] + level[(cy - 1) * cols + cx - 1]) / 4 else 0
                if (low < near) near else low / 2
            }
        }
        for (cy in 0 until lines) for (cx in 0 until cols) {
            var sum = 0
            val mx = cx.coerceIn(2, max(2, cols - 3))
            val my = cy.coerceIn(2, max(2, lines - 3))
            for (dy in -2..2) for (dx in -2..2) sum += level[(my + dy).coerceIn(0, lines - 1) * cols + (mx + dx).coerceIn(0, cols - 1)]
            val edge = sum / 25
            for (y in cy * CELL until min((cy + 1) * CELL, height)) for (x in cx * CELL until min((cx + 1) * CELL, width)) {
                dark[y * width + x] = (luma[y * stride + x].toInt() and 255) <= edge
            }
        }
    }

    /** Whether five runs are 1:1:3:1:1. */
    private fun rings(r: IntArray): Boolean {
        val all = r.sum()
        if (all < 7 || r.any { it == 0 }) return false
        val m = all / 7f
        val off = m / 1.7f
        return abs(m - r[0]) < off && abs(m - r[1]) < off && abs(3 * m - r[2]) < 3 * off && abs(m - r[3]) < off && abs(m - r[4]) < off
    }

    private fun rows() {
        val step = max(2, height / 240)
        val r = IntArray(5)
        for (y in step / 2 until height step step) {
            r.fill(0)
            var state = 0
            for (x in 0..width) {
                val on = x < width && dark[y * width + x]
                if (x < width && on == (state % 2 == 0)) {
                    r[state]++
                    continue
                }
                if (state < 4) {
                    // A light place before the first dark one isn't a run.
                    if (state == 0 && r[0] == 0) continue
                    r[++state] = 1
                    continue
                }
                if (rings(r)) middle(x - r[4] - r[3] - r[2] / 2f, y, r.sum())
                r[0] = r[2]
                r[1] = r[3]
                r[2] = r[4]
                r[3] = 1
                r[4] = 0
                state = 3
            }
        }
    }

    /** The five runs through a point in one direction; the place of their middle and their length. */
    private fun through(x: Int, y: Int, dx: Int, dy: Int, most: Int): Pair<Float, Int>? {
        if (!at(x, y)) return null
        val r = IntArray(5)
        var i = 0
        while (at(x - i * dx, y - i * dy)) i++
        val back = i - 1
        r[2] = i
        fun run(from: Int, sign: Int, on: Boolean): Int {
            var k = from
            while (k - from <= most) {
                val px = x + sign * k * dx
                val py = y + sign * k * dy
                if (px !in 0 until width || py !in 0 until height || dark[py * width + px] != on) break
                k++
            }
            return k - from
        }
        r[1] = run(i, -1, false)
        r[0] = run(i + r[1], -1, true)
        val fore = run(1, 1, true)
        r[2] += fore
        r[3] = run(1 + fore, 1, false)
        r[4] = run(1 + fore + r[3], 1, true)
        if (!rings(r)) return null
        return (fore - back) / 2f to r.sum()
    }

    private fun middle(x: Float, y: Int, wide: Int) {
        val (down, tall) = through(x.toInt(), y, 0, 1, wide) ?: return
        if (abs(tall - wide) * 5 > 2 * wide * 2) return
        val cy = y + down
        val (over, again) = through(x.toInt(), cy.roundToInt(), 1, 0, wide) ?: return
        val cx = x.toInt() + over
        val module = (tall + again) / 14f
        val i = spots.indexOfFirst { abs(it.x - cx) <= it.module * 1.5f && abs(it.y - cy) <= it.module * 1.5f && abs(it.module - module) <= max(1f, it.module * 0.6f) }
        if (i < 0) spots += Spot(cx, cy, module) else {
            val s = spots[i]
            val n = s.seen + 1
            spots[i] = Spot((s.x * s.seen + cx) / n, (s.y * s.seen + cy) / n, (s.module * s.seen + module) / n, n)
        }
    }

    /** Top left, top right and bottom left: of all threes the one most like two equal sides with a right angle. */
    private fun corners(): Array<Spot>? {
        val some = spots.sortedByDescending { it.seen }.take(12).filter { it.seen >= 2 || spots.size <= 3 }
        var best: Array<Spot>? = null
        var least = 0.42f
        for (i in some.indices) for (j in i + 1 until some.size) for (k in j + 1 until some.size) {
            val t = listOf(some[i], some[j], some[k])
            val small = t.minOf { it.module }
            val large = t.maxOf { it.module }
            if (large > small * 1.9f) continue
            // The corner stands against the longest side.
            val (a, b, c) = listOf(Triple(t[0], t[1], t[2]), Triple(t[1], t[0], t[2]), Triple(t[2], t[0], t[1])).maxBy { (_, p, q) -> hypot(p.x - q.x, p.y - q.y) }
            val ab = hypot(a.x - b.x, a.y - b.y)
            val ac = hypot(a.x - c.x, a.y - c.y)
            val bc = hypot(b.x - c.x, b.y - c.y)
            if (min(ab, ac) < small * 10) continue
            val wrong = abs(ab - ac) / max(ab, ac) + abs(bc * bc - ab * ab - ac * ac) / (bc * bc) + (large / small - 1) * 0.15f
            if (wrong < least) {
                least = wrong
                val turn = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
                best = if (turn > 0) arrayOf(a, b, c) else arrayOf(a, c, b)
            }
        }
        return best
    }

    private fun decode(c: Array<Spot>): String? {
        val (tl, tr, bl) = c
        val m = (tl.module + tr.module + bl.module) / 3
        val across = hypot(tr.x - tl.x, tr.y - tl.y)
        val down = hypot(bl.x - tl.x, bl.y - tl.y)
        val guess = ((across + down) / 2 / m + 7 - 17) / 4
        val order = (1..Qr.MOST).sortedBy { abs(it - guess) }.take(3)
        for (version in order) sample(tl, tr, bl, version)?.let(Qr::read)?.takeIf { it.isNotEmpty() }?.let { return it }
        return null
    }

    private fun sample(tl: Spot, tr: Spot, bl: Spot, version: Int): Qr.Grid? {
        val size = Qr.sizeOf(version)
        val span = size - 7f
        val ux = (tr.x - tl.x) / span
        val uy = (tr.y - tl.y) / span
        val vx = (bl.x - tl.x) / span
        val vy = (bl.y - tl.y) / span
        // The small square lies 3 modules nearer than a fourth corner would.
        val fourth = if (version == 1) null else square(tl.x + (ux + vx) * (span - 3), tl.y + (uy + vy) * (span - 3), ux, uy, vx, vy)
        val far = if (fourth == null) span + 3.5f else span + 0.5f
        val p = fourth ?: P(tr.x + bl.x - tl.x, tr.y + bl.y - tl.y)
        val map = slant(
            floatArrayOf(3.5f, 3.5f, span + 3.5f, 3.5f, far, far, 3.5f, span + 3.5f),
            floatArrayOf(tl.x, tl.y, tr.x, tr.y, p.x, p.y, bl.x, bl.y),
        ) ?: return null
        val g = Qr.Grid(size)
        for (y in 0 until size) for (x in 0 until size) {
            val fx = x + 0.5f
            val fy = y + 0.5f
            val w = map[6] * fx + map[7] * fy + 1
            val px = (map[0] * fx + map[1] * fy + map[2]) / w
            val py = (map[3] * fx + map[4] * fy + map[5]) / w
            if (px < -1 || py < -1 || px > width || py > height) return null
            g[x, y] = at(px.toInt().coerceIn(0, width - 1), py.toInt().coerceIn(0, height - 1))
        }
        return g
    }

    /** The small square with its ring, near where it should be. */
    private fun square(x: Float, y: Float, ux: Float, uy: Float, vx: Float, vy: Float): P? {
        var most = 0
        var sx = 0f
        var sy = 0f
        var n = 0
        for (b in -20..20) for (a in -20..20) {
            val cx = x + (ux * a + vx * b) / 4
            val cy = y + (uy * a + vy * b) / 4
            var fits = 0
            for (j in -2..2) for (i in -2..2) {
                val on = at((cx + ux * i + vx * j).toInt(), (cy + uy * i + vy * j).toInt())
                if (on == (max(abs(i), abs(j)) != 1)) fits++
            }
            if (fits > most) {
                most = fits
                sx = 0f
                sy = 0f
                n = 0
            }
            if (fits == most) {
                sx += cx
                sy += cy
                n++
            }
        }
        return if (most >= 23) P(sx / n, sy / n) else null
    }

    /** The eight numbers that carry four points [from] onto four points [to]. */
    private fun slant(from: FloatArray, to: FloatArray): FloatArray? {
        val a = Array(8) { DoubleArray(9) }
        for (i in 0 until 4) {
            val x = from[i * 2].toDouble()
            val y = from[i * 2 + 1].toDouble()
            val u = to[i * 2].toDouble()
            val v = to[i * 2 + 1].toDouble()
            a[i * 2] = doubleArrayOf(x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u)
            a[i * 2 + 1] = doubleArrayOf(0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v)
        }
        for (i in 0 until 8) {
            val p = (i until 8).maxBy { abs(a[it][i]) }
            if (abs(a[p][i]) < 1e-9) return null
            a[i] = a[p].also { a[p] = a[i] }
            for (r in 0 until 8) if (r != i) {
                val f = a[r][i] / a[i][i]
                for (k in i..8) a[r][k] -= f * a[i][k]
            }
        }
        return FloatArray(8) { (a[it][8] / a[it][it]).toFloat() }
    }

    private companion object {
        const val CELL = 8
    }
}
