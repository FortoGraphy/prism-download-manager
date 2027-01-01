package app.prism.mobile.feature.player

import java.io.BufferedReader
import java.io.Closeable
import java.io.IOException
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

/** A small server on the phone itself: gives files in parts, and breaks when a test wants it to. */
class LocalServer : Closeable {
    class Asked(val path: String, val from: Long?, val to: Long?, val headers: Map<String, String>)

    private val socket = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
    private val open = ConcurrentHashMap.newKeySet<Socket>()
    val files = ConcurrentHashMap<String, ByteArray>()
    val asked = CopyOnWriteArrayList<Asked>()

    /** What to answer instead of the file; `null` = the file. */
    @Volatile var refuse: (Asked) -> Int? = { null }

    /** Knows `Range`. */
    @Volatile var parts = true

    /** How many bytes of a body to send before the connection drops; `null` = all of them. */
    @Volatile var cut: (Asked) -> Int? = { null }

    init {
        thread(isDaemon = true, name = "local-server") {
            while (!socket.isClosed) {
                val s = try { socket.accept() } catch (_: IOException) { break }
                open += s
                thread(isDaemon = true) {
                    try {
                        serve(s)
                    } catch (_: IOException) {
                    } finally {
                        open -= s
                        s.close()
                    }
                }
            }
        }
    }

    fun url(path: String) = "http://127.0.0.1:${socket.localPort}/$path"

    /** Drops every connection that is open. */
    fun drop() = open.forEach { it.close() }

    private fun serve(s: Socket) {
        s.tcpNoDelay = true
        val input: BufferedReader = s.getInputStream().bufferedReader(Charsets.ISO_8859_1)
        val out = s.getOutputStream()
        while (true) {
            val path = (input.readLine() ?: return).split(' ').getOrNull(1)?.removePrefix("/") ?: return
            val headers = HashMap<String, String>()
            while (true) {
                val line = input.readLine() ?: return
                if (line.isEmpty()) break
                headers[line.substringBefore(':').lowercase()] = line.substringAfter(':').trim()
            }
            val range = headers["range"]?.removePrefix("bytes=")?.split('-')
            val ask = Asked(path, range?.get(0)?.toLongOrNull(), range?.getOrNull(1)?.toLongOrNull(), headers)
            asked += ask
            val body = files[path.substringAfterLast('/')]
            val code = refuse(ask) ?: if (body == null) 404 else null
            if (code == DROP) return
            if (code != null || body == null) {
                out.write("HTTP/1.1 ${code ?: 404} No\r\nContent-Length: 0\r\n\r\n".toByteArray())
                out.flush()
                continue
            }
            val from = (ask.from ?: 0).toInt()
            if (parts && ask.from != null && from >= body.size) {
                out.write("HTTP/1.1 416 No\r\nContent-Range: bytes */${body.size}\r\nContent-Length: 0\r\n\r\n".toByteArray())
                out.flush()
                continue
            }
            val part = parts && ask.from != null
            val to = if (part) minOf(ask.to ?: Long.MAX_VALUE, body.size - 1L).toInt() else body.size - 1
            val start = if (part) from else 0
            val head = if (part) "HTTP/1.1 206 Part\r\nContent-Range: bytes $start-$to/${body.size}\r\n" else "HTTP/1.1 200 OK\r\n"
            out.write("${head}Content-Type: application/octet-stream\r\nContent-Length: ${to - start + 1}\r\n\r\n".toByteArray())
            val most = cut(ask)
            out.write(body, start, minOf(to - start + 1, most ?: Int.MAX_VALUE))
            out.flush()
            if (most != null && most < to - start + 1) return
        }
    }

    override fun close() {
        socket.close()
        drop()
    }

    companion object {
        /** For [refuse]: the connection ends without an answer. */
        const val DROP = -1
    }
}
