package app.prism.mobile.feature.send

import kotlin.math.abs
import kotlin.math.max

/**
 * QR codes as ISO 18004 describes them, versions 1 to 10: far more than an address needs. Only
 * the code itself is here; finding one in a picture is in `QrReader`.
 */
internal object Qr {
    const val MOST = 10

    // By version, for the levels L, M, Q, H.
    private val CHECKS = arrayOf(
        intArrayOf(7, 10, 15, 20, 26, 18, 20, 24, 30, 18), intArrayOf(10, 16, 26, 18, 24, 16, 18, 22, 22, 26),
        intArrayOf(13, 22, 18, 26, 18, 24, 18, 22, 20, 24), intArrayOf(17, 28, 22, 16, 22, 28, 26, 26, 24, 28),
    )
    private val BLOCKS = arrayOf(
        intArrayOf(1, 1, 1, 1, 1, 2, 2, 2, 2, 4), intArrayOf(1, 1, 1, 2, 2, 4, 4, 4, 5, 5),
        intArrayOf(1, 1, 2, 2, 4, 4, 6, 6, 8, 8), intArrayOf(1, 1, 2, 4, 4, 4, 5, 6, 8, 8),
    )

    /** The two bits a level has in the code. */
    private val LEVEL_BITS = intArrayOf(1, 0, 3, 2)
    private const val M = 1

    class Grid(val size: Int) {
        val dark = BooleanArray(size * size)
        operator fun get(x: Int, y: Int) = dark[y * size + x]
        operator fun set(x: Int, y: Int, on: Boolean) { dark[y * size + x] = on }
    }

    // ----- numbers of the field GF(256)

    private val EXP = IntArray(512)
    private val LOG = IntArray(256)

    init {
        var x = 1
        for (i in 0 until 255) {
            EXP[i] = x
            LOG[x] = i
            x = x shl 1
            if (x > 255) x = x xor 0x11d
        }
        for (i in 255 until 512) EXP[i] = EXP[i - 255]
    }

    private fun mul(a: Int, b: Int) = if (a == 0 || b == 0) 0 else EXP[LOG[a] + LOG[b]]
    private fun div(a: Int, b: Int) = if (a == 0) 0 else EXP[LOG[a] + 255 - LOG[b]]

    // ----- the shape of a version

    fun sizeOf(version: Int) = version * 4 + 17

    private fun words(version: Int): Int {
        var bits = (16 * version + 128) * version + 64
        if (version >= 2) {
            val n = version / 7 + 2
            bits -= (25 * n - 10) * n - 55
            if (version >= 7) bits -= 36
        }
        return bits / 8
    }

    private fun marks(version: Int): IntArray {
        if (version == 1) return IntArray(0)
        val n = version / 7 + 2
        val step = (version * 8 + n * 3 + 5) / (n * 4 - 4) * 2
        return IntArray(n) { if (it == 0) 6 else sizeOf(version) - 7 - (n - 1 - it) * step }
    }

    /** The patterns every code of this version has, and which places they take. */
    private fun frame(version: Int): Pair<Grid, BooleanArray> {
        val size = sizeOf(version)
        val g = Grid(size)
        val taken = BooleanArray(size * size)
        fun put(x: Int, y: Int, on: Boolean) {
            if (x !in 0 until size || y !in 0 until size) return
            g[x, y] = on
            taken[y * size + x] = true
        }
        for (i in 0 until size) {
            put(6, i, i % 2 == 0)
            put(i, 6, i % 2 == 0)
        }
        for ((cx, cy) in listOf(3 to 3, size - 4 to 3, 3 to size - 4)) for (dy in -4..4) for (dx in -4..4) {
            val far = max(abs(dx), abs(dy))
            put(cx + dx, cy + dy, far != 2 && far != 4)
        }
        val at = marks(version)
        for (i in at.indices) for (j in at.indices) {
            if (i == 0 && j == 0 || i == 0 && j == at.lastIndex || i == at.lastIndex && j == 0) continue
            for (dy in -2..2) for (dx in -2..2) put(at[i] + dx, at[j] + dy, max(abs(dx), abs(dy)) != 1)
        }
        // Places of the format, and of the version from 7 on; filled in later or not needed.
        for (i in 0..8) {
            if (i != 6) {
                put(8, i, false)
                put(i, 8, false)
            }
            if (i < 8) {
                put(size - 1 - i, 8, false)
                put(8, size - 1 - i, false)
            }
        }
        put(8, size - 8, true)
        if (version >= 7) {
            var rest = version
            repeat(12) { rest = (rest shl 1) xor ((rest ushr 11) * 0x1f25) }
            val bits = version shl 12 or rest
            for (i in 0 until 18) {
                val on = bits ushr i and 1 != 0
                put(size - 11 + i % 3, i / 3, on)
                put(i / 3, size - 11 + i % 3, on)
            }
        }
        return g to taken
    }

    private fun flips(mask: Int, x: Int, y: Int): Boolean = when (mask) {
        0 -> (x + y) % 2
        1 -> y % 2
        2 -> x % 3
        3 -> (x + y) % 3
        4 -> (x / 3 + y / 2) % 2
        5 -> x * y % 2 + x * y % 3
        6 -> (x * y % 2 + x * y % 3) % 2
        else -> ((x + y) % 2 + x * y % 3) % 2
    } == 0

    /** Goes through the places of data in their order: pairs of columns from the right, up and down. */
    private inline fun walk(size: Int, taken: BooleanArray, step: (x: Int, y: Int) -> Unit) {
        var right = size - 1
        var up = true
        while (right > 0) {
            if (right == 6) right--
            for (v in 0 until size) for (j in 0..1) {
                val y = if (up) size - 1 - v else v
                if (!taken[y * size + right - j]) step(right - j, y)
            }
            up = !up
            right -= 2
        }
    }

    private fun format(level: Int, mask: Int): Int {
        val data = LEVEL_BITS[level] shl 3 or mask
        var rest = data
        repeat(10) { rest = (rest shl 1) xor ((rest ushr 9) * 0x537) }
        return (data shl 10 or rest) xor 0x5412
    }

    /** Where bit [i] of the format lies: beside the top left corner, and split beside the other two. */
    private fun formatPlaces(i: Int, size: Int): Pair<Pair<Int, Int>, Pair<Int, Int>> {
        val first = when {
            i < 6 -> 8 to i
            i == 6 -> 8 to 7
            i == 7 -> 8 to 8
            i == 8 -> 7 to 8
            else -> 14 - i to 8
        }
        return first to if (i < 8) size - 1 - i to 8 else 8 to size - 15 + i
    }

    // ----- writing

    /** The code of [text] at level M; `null` when it is too long. Of the eight [masks] the one easiest to read. */
    fun write(text: String, masks: IntRange = 0..7): Grid? {
        val data = text.encodeToByteArray()
        val version = (1..MOST).firstOrNull { v ->
            val room = words(v) - CHECKS[M][v - 1] * BLOCKS[M][v - 1]
            4 + (if (v < 10) 8 else 16) + data.size * 8 <= room * 8
        } ?: return null
        val room = words(version) - CHECKS[M][version - 1] * BLOCKS[M][version - 1]
        val bits = ArrayList<Boolean>(room * 8)
        fun add(value: Int, count: Int) { for (i in count - 1 downTo 0) bits += value ushr i and 1 != 0 }
        add(4, 4)
        add(data.size, if (version < 10) 8 else 16)
        data.forEach { add(it.toInt() and 255, 8) }
        add(0, minOf(4, room * 8 - bits.size))
        while (bits.size % 8 != 0) bits += false
        var pad = 0xec
        while (bits.size < room * 8) {
            add(pad, 8)
            pad = pad xor 0xec xor 0x11
        }
        val all = spread(IntArray(room) { i -> (0 until 8).fold(0) { a, b -> a shl 1 or if (bits[i * 8 + b]) 1 else 0 } }, version, M)

        val size = sizeOf(version)
        val (base, taken) = frame(version)
        var n = 0
        walk(size, taken) { x, y ->
            if (n < all.size * 8) base[x, y] = all[n ushr 3] ushr (7 - (n and 7)) and 1 != 0
            n++
        }
        return masks.map { mask ->
            val g = Grid(size)
            base.dark.copyInto(g.dark)
            for (y in 0 until size) for (x in 0 until size) if (!taken[y * size + x] && flips(mask, x, y)) g[x, y] = !g[x, y]
            val f = format(M, mask)
            for (i in 0 until 15) {
                val on = f ushr i and 1 != 0
                val (a, b) = formatPlaces(i, size)
                g[a.first, a.second] = on
                g[b.first, b.second] = on
            }
            g
        }.minBy(::penalty)
    }

    private fun spread(data: IntArray, version: Int, level: Int): IntArray {
        val blocks = BLOCKS[level][version - 1]
        val checks = CHECKS[level][version - 1]
        val total = words(version)
        val short = total / blocks - checks
        val long = total % blocks
        var from = 0
        val parts = List(blocks) { b ->
            val n = short + if (b >= blocks - long) 1 else 0
            data.copyOfRange(from, from + n).also { from += n }
        }
        val ends = parts.map { remainder(it, checks) }
        val out = ArrayList<Int>(total)
        for (i in 0..short) parts.forEach { if (i < it.size) out += it[i] }
        for (i in 0 until checks) ends.forEach { out += it[i] }
        return out.toIntArray()
    }

    private fun remainder(data: IntArray, count: Int): IntArray {
        var by = intArrayOf(1)
        for (i in 0 until count) {
            val next = IntArray(by.size + 1)
            by.forEachIndexed { k, v ->
                next[k] = next[k] xor v
                next[k + 1] = next[k + 1] xor mul(v, EXP[i])
            }
            by = next
        }
        val r = IntArray(count)
        for (d in data) {
            val f = d xor r[0]
            r.copyInto(r, 0, 1)
            r[count - 1] = 0
            for (i in 0 until count) r[i] = r[i] xor mul(by[i + 1], f)
        }
        return r
    }

    /** How hard a code would be to read: long runs, blocks, shapes like the corners, too much of one colour. */
    private fun penalty(g: Grid): Int {
        val n = g.size
        var sum = 0
        for (turn in 0..1) for (a in 0 until n) {
            fun at(b: Int) = if (turn == 0) g[b, a] else g[a, b]
            var run = 1
            for (b in 1..n) {
                if (b < n && at(b) == at(b - 1)) run++ else {
                    if (run >= 5) sum += run - 2
                    run = 1
                }
            }
            for (b in 0..n - 11) {
                val like = (0 until 7).all { at(b + it) == (it != 1 && it != 5) } && (7 until 11).none { at(b + it) }
                val back = (0 until 4).none { at(b + it) } && (0 until 7).all { at(b + 4 + it) == (it != 1 && it != 5) }
                if (like || back) sum += 40
            }
        }
        for (y in 0 until n - 1) for (x in 0 until n - 1) if (g[x, y] == g[x + 1, y] && g[x, y] == g[x, y + 1] && g[x, y] == g[x + 1, y + 1]) sum += 3
        return sum + abs(g.dark.count { it } * 20 - n * n * 10) / (n * n) * 10
    }

    // ----- reading

    /** The text of a code; `null` when it can't be read. */
    fun read(g: Grid): String? {
        val version = (g.size - 17) / 4
        if (version !in 1..MOST || g.size != sizeOf(version)) return null
        var one = 0
        var two = 0
        for (i in 0 until 15) {
            val (a, b) = formatPlaces(i, g.size)
            if (g[a.first, a.second]) one = one or (1 shl i)
            if (g[b.first, b.second]) two = two or (1 shl i)
        }
        val (level, mask, wrong) = (0 until 32).map { f ->
            val bits = format(f / 8, f % 8)
            Triple(f / 8, f % 8, minOf((bits xor one).countOneBits(), (bits xor two).countOneBits()))
        }.minBy { it.third }
        if (wrong > 3) return null

        val (_, taken) = frame(version)
        val all = IntArray(words(version))
        var n = 0
        walk(g.size, taken) { x, y ->
            if (n < all.size * 8 && g[x, y] != flips(mask, x, y)) all[n ushr 3] = all[n ushr 3] or (1 shl (7 - (n and 7)))
            n++
        }
        return gather(all, version, level)?.let { text(it, version) }
    }

    private fun gather(all: IntArray, version: Int, level: Int): IntArray? {
        val blocks = BLOCKS[level][version - 1]
        val checks = CHECKS[level][version - 1]
        val short = all.size / blocks - checks
        val long = all.size % blocks
        val parts = List(blocks) { b -> IntArray(short + checks + if (b >= blocks - long) 1 else 0) }
        var k = 0
        for (i in 0..short) parts.forEach { if (i < it.size - checks) it[i] = all[k++] }
        for (i in 0 until checks) parts.forEach { it[it.size - checks + i] = all[k++] }
        val out = ArrayList<Int>()
        for (p in parts) {
            if (!repair(p, checks)) return null
            for (i in 0 until p.size - checks) out += p[i]
        }
        return out.toIntArray()
    }

    /** Reed-Solomon: puts up to half of [checks] wrong bytes right. */
    private fun repair(w: IntArray, checks: Int): Boolean {
        fun syndromes() = IntArray(checks) { i -> w.fold(0) { a, v -> mul(a, EXP[i]) xor v } }
        val s = syndromes()
        if (s.all { it == 0 }) return true
        // Berlekamp-Massey: the shortest rule that makes the syndromes.
        var c = intArrayOf(1)
        var b = intArrayOf(1)
        var l = 0
        var m = 1
        var last = 1
        for (n in 0 until checks) {
            var d = s[n]
            for (i in 1..l) if (i < c.size) d = d xor mul(c[i], s[n - i])
            if (d == 0) {
                m++
                continue
            }
            val old = c
            val f = div(d, last)
            c = IntArray(max(c.size, b.size + m)) { if (it < old.size) old[it] else 0 }
            b.forEachIndexed { i, v -> c[i + m] = c[i + m] xor mul(f, v) }
            if (2 * l <= n) {
                l = n + 1 - l
                b = old
                last = d
                m = 1
            } else {
                m++
            }
        }
        if (l * 2 > checks) return false
        val places = (w.indices).filter { p -> c.foldIndexed(0) { i, a, v -> a xor mul(v, EXP[(255 - p) * i % 255]) } == 0 }
        if (places.size != l) return false
        // Forney: how much is wrong at each place.
        val omega = IntArray(checks) { i -> (0..i).fold(0) { a, k -> if (k < c.size) a xor mul(c[k], s[i - k]) else a } }
        for (p in places) {
            val back = (255 - p) % 255
            val top = omega.foldIndexed(0) { i, a, v -> a xor mul(v, EXP[back * i % 255]) }
            var under = 0
            for (i in 1 until c.size step 2) under = under xor mul(c[i], EXP[back * (i - 1) % 255])
            if (under == 0) return false
            w[w.size - 1 - p] = w[w.size - 1 - p] xor mul(EXP[p], div(top, under))
        }
        return syndromes().all { it == 0 }
    }

    private const val LETTERS = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:"

    private fun text(data: IntArray, version: Int): String? {
        var at = 0
        val end = data.size * 8
        fun take(n: Int): Int {
            var v = 0
            repeat(n) { v = v shl 1 or (if (at < end) data[at ushr 3] ushr (7 - (at and 7)) and 1 else 0); at++ }
            return v
        }
        val out = java.io.ByteArrayOutputStream()
        fun say(s: String) = out.write(s.toByteArray())
        while (end - at >= 4) {
            when (take(4)) {
                0 -> break
                1 -> {
                    var n = take(if (version < 10) 10 else 12)
                    while (n > 0 && at < end) {
                        val k = minOf(n, 3)
                        say(take(k * 3 + 1).toString().padStart(k, '0'))
                        n -= k
                    }
                }
                2 -> {
                    var n = take(if (version < 10) 9 else 11)
                    while (n > 1 && at < end) {
                        val v = take(11)
                        if (v >= 45 * 45) return null
                        say("${LETTERS[v / 45]}${LETTERS[v % 45]}")
                        n -= 2
                    }
                    if (n == 1) say((LETTERS.getOrNull(take(6)) ?: return null).toString())
                }
                4 -> {
                    val n = take(if (version < 10) 8 else 16)
                    if (at + n * 8 > end) return null
                    repeat(n) { out.write(take(8)) }
                }
                // Which alphabet the bytes are in: all that matters here is plain ASCII.
                7 -> if (take(1) == 1) take(if (take(1) == 0) 14 else 21)  else take(7)
                else -> return null
            }
            if (at > end) return null
        }
        return out.toString("UTF-8")
    }
}
