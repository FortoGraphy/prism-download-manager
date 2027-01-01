package app.prism.mobile.feature.player

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.HttpDataSource
import androidx.test.ext.junit.runners.AndroidJUnit4
import java.io.ByteArrayOutputStream
import okhttp3.OkHttpClient
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Reading an address in small parts looks like one file to the player. */
@OptIn(UnstableApi::class)
@RunWith(AndroidJUnit4::class)
class PartSourceTest {
    private val server = LocalServer()
    private val body = ByteArray(100_003) { (it * 31 % 251).toByte() }.also { server.files["f"] = it }
    private val client = OkHttpClient()

    @After fun end() = server.close()

    private fun source(part: Long?) = PartSource(client, mapOf("X-Test" to "yes", "User-Agent" to "test"), part)
    private fun spec(from: Long = 0, length: Long = C.LENGTH_UNSET.toLong()) = DataSpec.Builder().setUri(Uri.parse(server.url("f"))).setPosition(from).setLength(length).build()

    private fun PartSource.all(spec: DataSpec): Pair<Long, ByteArray> {
        val length = open(spec)
        val out = ByteArrayOutputStream()
        val b = ByteArray(7000)
        while (true) {
            val n = read(b, 0, b.size)
            if (n == C.RESULT_END_OF_INPUT) break
            out.write(b, 0, n)
        }
        close()
        return length to out.toByteArray()
    }

    @Test fun asksForNoMoreThanAPart() {
        val (length, bytes) = source(16_000).all(spec())
        assertEquals(body.size.toLong(), length)
        assertArrayEquals(body, bytes)
        assertEquals(7, server.asked.size)
        for (a in server.asked) {
            assertTrue("${a.from}-${a.to}", a.to!! - a.from!! + 1 <= 16_000)
            assertEquals("yes", a.headers["x-test"])
            assertEquals("test", a.headers["user-agent"])
            assertEquals("identity", a.headers["accept-encoding"])
        }
    }

    @Test fun withoutALimitItIsOneRequest() {
        assertArrayEquals(body, source(null).all(spec()).second)
        assertEquals(1, server.asked.size)
    }

    @Test fun readsFromTheMiddleAndOnlyWhatIsWanted() {
        val (length, bytes) = source(16_000).all(spec(50_000, 20_001))
        assertEquals(20_001, length)
        assertArrayEquals(body.copyOfRange(50_000, 70_001), bytes)
        assertEquals(70_000L, server.asked.last().to)
    }

    @Test fun aServerWithoutPartsWorksToo() {
        server.parts = false
        val (length, bytes) = source(16_000).all(spec(99_000))
        assertEquals(1003, length)
        assertArrayEquals(body.copyOfRange(99_000, body.size), bytes)
        assertEquals("the whole file came with the first answer", 1, server.asked.size)
    }

    @Test fun behindTheEndIsNothing() {
        val (length, bytes) = source(16_000).all(spec(body.size.toLong()))
        assertEquals(0, length)
        assertEquals(0, bytes.size)
    }

    @Test fun aRefusalSaysItsCode() {
        server.refuse = { 403 }
        val e = assertThrows(HttpDataSource.InvalidResponseCodeException::class.java) { source(16_000).open(spec()) }
        assertEquals(403, e.responseCode)
        // Also in the middle, when the address stopped working meanwhile.
        server.refuse = { if ((it.from ?: 0) >= 32_000) 403 else null }
        assertEquals(403, assertThrows(HttpDataSource.InvalidResponseCodeException::class.java) { source(16_000).all(spec()) }.responseCode)
    }

    @Test fun aDroppedConnectionIsNoEnd() {
        server.cut = { if (it.from == 16_000L) 5 else null }
        assertThrows(HttpDataSource.HttpDataSourceException::class.java) { source(16_000).all(spec()) }
    }

    @Test fun closedInTheMiddleItLetsGo() {
        val s = source(null)
        s.open(spec())
        s.read(ByteArray(10), 0, 10)
        s.close()
        // And can be used again.
        assertArrayEquals(body, s.all(spec()).second)
    }
}
