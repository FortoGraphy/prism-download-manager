package app.prism.mobile.feature.send

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.math.BigInteger
import java.util.Random
import kotlin.math.cos
import kotlin.math.sin

class QrTest {
    private fun grid(size: Int, hex: String): Qr.Grid {
        val bits = BigInteger(hex, 16).toString(2).drop(1)
        return Qr.Grid(size).also { g -> bits.forEachIndexed { i, b -> g.dark[i] = b == '1' } }
    }

    /** Codes made by another program (segno 1.6.6). */
    private val others: List<List<String>> = checkNotNull(javaClass.getResource("/qr.txt")).readText().lines().filter { it.isNotBlank() }.map { it.split('|') }

    @Test
    fun readsCodesOfAnotherProgram() = others.forEach { (text, _, _, _, size, hex) -> assertEquals(text, Qr.read(grid(size.toInt(), hex))) }

    private operator fun <T> List<T>.component6() = this[5]

    /** The same text at the same level and with the same mask gives the very same code. */
    @Test
    fun writesWhatAnotherProgramWrites() {
        // The first eight are one text with each of the masks; it fills its code to the last byte.
        for ((text, _, _, mask, size, hex) in others.take(8)) {
            val ours = checkNotNull(Qr.write(text, mask.toInt()..mask.toInt()))
            assertEquals(size.toInt(), ours.size)
            assertTrue("mask $mask", grid(ours.size, hex).dark.contentEquals(ours.dark))
        }
    }

    @Test
    fun everyLengthThatFits() {
        for (n in 1..170) {
            val text = "a/ř9".repeat(60).take(n)
            assertEquals(text, Qr.read(checkNotNull(Qr.write(text)) { "$n" }))
        }
        assertNull(Qr.write("x".repeat(214)))
        assertNotNull(Qr.write("x".repeat(213)))
    }

    @Test
    fun aDamagedCodeIsReadOrRefusedButNeverWrong() {
        val r = Random(5)
        val text = "prism://send/192.168.1.20"
        var read = 0
        repeat(400) {
            val g = checkNotNull(Qr.write(text))
            repeat(1 + it / 20) { g.dark[r.nextInt(g.dark.size)] = r.nextBoolean() }
            when (Qr.read(g)) {
                text -> read++
                null -> Unit
                else -> error("a wrong text")
            }
        }
        assertTrue("$read of 400", read > 250)
        repeat(300) { Qr.read(Qr.Grid(21 + 4 * r.nextInt(12)).also { g -> for (i in g.dark.indices) g.dark[i] = r.nextBoolean() }) }
        assertNull(Qr.read(Qr.Grid(20)))
    }

    /** What a camera sees: turned, slanted, blurred, noisy, half in a shadow, with other things around. */
    private fun photo(g: Qr.Grid, w: Int, h: Int, module: Double, turn: Double, slant: Double, noise: Double, r: Random): ByteArray {
        val n = g.size
        fun light(x: Double, y: Double): Double {
            val dx = x - w / 2.0
            val dy = y - h / 2.0
            // Farther on one side than on the other.
            val z = 1 + slant * dx / w
            val u = (cos(turn) * dx + sin(turn) * dy) / z / module + n / 2.0
            val v = (-sin(turn) * dx + cos(turn) * dy) / z / module + n / 2.0
            if (u < -4 || v < -4 || u >= n + 4 || v >= n + 4) return if (((x / 23).toInt() + (y / 31).toInt()) % 3 == 0) 0.25 else 0.6
            if (u < 0 || v < 0 || u >= n || v >= n) return 0.95
            return if (g[u.toInt(), v.toInt()]) 0.08 else 0.95
        }
        val out = ByteArray(w * h)
        for (y in 0 until h) for (x in 0 until w) {
            var sum = 0.0
            for (dy in -1..1) for (dx in -1..1) sum += light(x + dx * 0.8, y + dy * 0.8)
            val shade = if (x + y > (w + h) / 2) 0.55 else 1.0
            out[y * w + x] = ((sum / 9 * shade + r.nextGaussian() * noise) * 235 + 10).toInt().coerceIn(0, 255).toByte()
        }
        return out
    }

    @Test
    fun readsPhotos() {
        val r = Random(11)
        val bad = ArrayList<String>()
        val reader = QrReader(640, 480)
        for (i in 0 until 45) {
            val text = "prism://send/192.168.${r.nextInt(256)}.${r.nextInt(256)}" + if (i % 3 == 0) ":53317" else ""
            val module = 4.0 + r.nextDouble() * 7
            val turn = r.nextDouble() * 6.283
            val slant = (r.nextDouble() - 0.5) * 0.7
            val noise = r.nextDouble() * 0.06
            val said = reader.read(photo(checkNotNull(Qr.write(text)), 640, 480, module, turn, slant, noise, r))
            if (said != null) assertEquals(text, said) else bad += "module %.1f turn %.2f slant %.2f noise %.3f".format(module, turn, slant, noise)
        }
        // A camera shows 15 pictures a second, so one that can't be read doesn't matter.
        assertTrue("${bad.size} of 45:\n" + bad.joinToString("\n"), bad.size <= 2)
    }

    @Test
    fun aPictureWithoutACodeSaysNothing() {
        val r = Random(3)
        val reader = QrReader(320, 240)
        repeat(20) { assertNull(reader.read(ByteArray(320 * 240) { r.nextInt(256).toByte() })) }
        assertNull(reader.read(ByteArray(320 * 240)))
        assertNull(reader.read(ByteArray(320 * 240) { 127 }))
    }
}
