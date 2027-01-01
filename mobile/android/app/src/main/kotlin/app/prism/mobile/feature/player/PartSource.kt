package app.prism.mobile.feature.player

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.PlaybackException
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.BaseDataSource
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSourceException
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.HttpDataSource
import java.io.IOException
import java.io.InputStream
import java.net.Authenticator
import java.net.InetSocketAddress
import java.net.PasswordAuthentication
import java.net.Proxy
import java.net.URI
import java.net.URLDecoder
import java.util.concurrent.TimeUnit
import okhttp3.Call
import okhttp3.Credentials
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response

/**
 * Reads an address for the player in requests of at most [part] bytes: video servers slow down one
 * long request, but not many smaller ones. To the player it looks like one file.
 */
@OptIn(UnstableApi::class)
internal class PartSource(
    private val client: OkHttpClient,
    private val headers: Map<String, String>,
    private val part: Long?,
    /** It tells the address it was given: [Watched] would keep another one and ask it long after it ran out. */
    private val steady: Boolean = false,
) : BaseDataSource(true) {
    private var spec: DataSpec? = null
    private var call: Call? = null
    private var response: Response? = null
    private var stream: InputStream? = null

    /** Where the next byte is, where the reading ends and how long the whole file is; -1 = not known. */
    private var at = 0L
    private var end = NONE
    private var size = NONE

    /** Bytes the current request still has to bring, -1 = until it ends. */
    private var left = 0L
    private var started = false

    override fun open(spec: DataSpec): Long {
        this.spec = spec
        at = spec.position
        end = if (spec.length == C.LENGTH_UNSET.toLong()) NONE else spec.position + spec.length
        size = NONE
        transferInitializing(spec)
        request(spec)
        started = true
        transferStarted(spec)
        val last = if (end != NONE) end else size
        return if (last == NONE) C.LENGTH_UNSET.toLong() else (last - at).coerceAtLeast(0)
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (length == 0) return 0
        val spec = spec ?: return C.RESULT_END_OF_INPUT
        try {
            while (true) {
                if (end != NONE && at >= end) return C.RESULT_END_OF_INPUT
                if (left == 0L) {
                    if (size != NONE && at >= size) return C.RESULT_END_OF_INPUT
                    shut()
                    request(spec)
                    if (left == 0L) return C.RESULT_END_OF_INPUT
                }
                val room = if (left == NONE) length else minOf(length.toLong(), left).toInt()
                val n = stream?.read(buffer, offset, room) ?: -1
                if (n > 0) {
                    at += n
                    if (left != NONE) left -= n
                    bytesTransferred(n)
                    return n
                }
                // The server closed the connection before the end it promised.
                if (left != NONE) throw IOException("the server ended ${left} bytes too early")
                if (size != NONE && at < size) throw IOException("the server ended too early")
                return C.RESULT_END_OF_INPUT
            }
        } catch (e: HttpDataSource.HttpDataSourceException) {
            throw e
        } catch (e: IOException) {
            throw HttpDataSource.HttpDataSourceException.createForIOException(e, spec, HttpDataSource.HttpDataSourceException.TYPE_READ)
        }
    }

    /** Asks for the next part; [left], [size] and [stream] are set from the answer. */
    private fun request(spec: DataSpec) {
        val to = listOfNotNull(part?.let { at + it }, end.takeIf { it != NONE }, size.takeIf { it != NONE }).minOrNull()
        val request = Request.Builder().url(spec.uri.toString()).apply {
            headers.forEach { (k, v) -> header(k, v) }
            spec.httpRequestHeaders.forEach { (k, v) -> header(k, v) }
            // Compressed, the bytes would be counted wrong.
            header("Accept-Encoding", "identity")
            if (to != null || at > 0) header("Range", "bytes=$at-${to?.minus(1) ?: ""}")
        }.build()
        val answer = try {
            client.newCall(request).also { call = it }.execute()
        } catch (e: IOException) {
            throw HttpDataSource.HttpDataSourceException.createForIOException(e, spec, HttpDataSource.HttpDataSourceException.TYPE_OPEN)
        }
        response = answer
        val total = total(answer.header("Content-Range"))
        when {
            answer.code == 206 -> {
                total?.let { size = it }
                left = answer.body?.contentLength()?.takeIf { it >= 0 } ?: if (to != null) minOf(to, total ?: to) - at else NONE
                stream = answer.body?.byteStream()
            }
            // The server knows no parts: it sends everything from the start.
            answer.isSuccessful -> {
                val length = answer.body?.contentLength() ?: NONE
                if (length >= 0) size = length
                stream = answer.body?.byteStream()
                left = if (length >= 0) length - at else NONE
                if (length in 0 until at) throw DataSourceException(PlaybackException.ERROR_CODE_IO_READ_POSITION_OUT_OF_RANGE)
                skip(at, spec)
            }
            answer.code == 416 && total != null && at >= total -> {
                size = total
                left = 0
            }
            else -> {
                val fields = answer.headers.toMultimap()
                shut()
                throw HttpDataSource.InvalidResponseCodeException(
                    answer.code, answer.message, if (answer.code == 416) DataSourceException(PlaybackException.ERROR_CODE_IO_READ_POSITION_OUT_OF_RANGE) else null,
                    fields, spec, ByteArray(0),
                )
            }
        }
    }

    private fun skip(bytes: Long, spec: DataSpec) {
        var rest = bytes
        val waste = ByteArray(16 * 1024)
        while (rest > 0) {
            if (Thread.currentThread().isInterrupted) throw java.io.InterruptedIOException()
            val n = stream?.read(waste, 0, minOf(rest, waste.size.toLong()).toInt()) ?: -1
            if (n < 0) throw HttpDataSource.HttpDataSourceException(spec, PlaybackException.ERROR_CODE_IO_READ_POSITION_OUT_OF_RANGE, HttpDataSource.HttpDataSourceException.TYPE_OPEN)
            rest -= n
        }
    }

    override fun getUri(): Uri? = if (steady) spec?.uri else response?.request?.url?.toString()?.let(Uri::parse) ?: spec?.uri

    override fun getResponseHeaders(): Map<String, List<String>> = response?.headers?.toMultimap().orEmpty()

    override fun close() {
        shut()
        spec = null
        if (started) {
            started = false
            transferEnded()
        }
    }

    private fun shut() {
        // Reading the rest of a part only to keep the connection would cost data: cancel closes it at
        // once. A part read to its end keeps the connection for the next one.
        if (left != 0L) call?.cancel()
        try {
            response?.close()
        } catch (_: IOException) {
        }
        call = null
        response = null
        stream = null
    }

    class Factory(
        private val client: OkHttpClient, private val headers: Map<String, String>, private val part: Long? = null, private val steady: Boolean = false,
    ) : DataSource.Factory {
        override fun createDataSource(): DataSource = PartSource(client, headers, part?.takeIf { it > 0 }, steady)
    }

    companion object {
        private const val NONE = -1L

        /** "bytes 0-99/1234" → 1234. */
        internal fun total(range: String?): Long? = range?.substringAfterLast('/', "")?.trim()?.toLongOrNull()
    }
}

/** One set of connections for each proxy; the last one is kept, so the next video starts faster. */
internal class Connections {
    private val plain by lazy {
        OkHttpClient.Builder().connectTimeout(12, TimeUnit.SECONDS).readTimeout(15, TimeUnit.SECONDS).followSslRedirects(true).build()
    }
    private var last: Pair<String, OkHttpClient>? = null

    /** @param proxy as the core gives it: "http://user:password@host:port", "socks5h://…". */
    fun client(proxy: String?): OkHttpClient {
        if (proxy.isNullOrBlank()) return plain
        last?.let { (name, client) -> if (name == proxy) return client }
        return through(ProxyAddress.of(proxy) ?: throw IOException("the proxy can't be read")).also { last = proxy to it }
    }

    private fun through(p: ProxyAddress): OkHttpClient = plain.newBuilder().apply {
        // The name of the site is looked up by the proxy, not here.
        proxy(Proxy(if (p.socks) Proxy.Type.SOCKS else Proxy.Type.HTTP, InetSocketAddress.createUnresolved(p.host, p.port)))
        if (p.user != null && !p.socks) {
            val key = Credentials.basic(p.user, p.password.orEmpty())
            proxyAuthenticator { _, response ->
                // Refused once with it, it would be refused again.
                if (response.request.header("Proxy-Authorization") != null) null
                else response.request.newBuilder().header("Proxy-Authorization", key).build()
            }
        }
        if (p.user != null && p.socks) SocksPasswords.add(p)
    }.build()
}

/** Java asks for the password of a SOCKS proxy only in one place for the whole process. */
private object SocksPasswords : Authenticator() {
    private val known = java.util.concurrent.ConcurrentHashMap<String, PasswordAuthentication>()

    fun add(p: ProxyAddress) {
        known["${p.host}:${p.port}"] = PasswordAuthentication(p.user, p.password.orEmpty().toCharArray())
        setDefault(this)
    }

    override fun getPasswordAuthentication(): PasswordAuthentication? =
        if (requestingProtocol?.startsWith("SOCKS", ignoreCase = true) != true) null
        else known["$requestingHost:$requestingPort"]
}

internal class ProxyAddress(val socks: Boolean, val host: String, val port: Int, val user: String?, val password: String?) {
    companion object {
        fun of(text: String): ProxyAddress? = try {
            val u = URI(if ("://" in text) text else "http://$text")
            val socks = u.scheme.orEmpty().startsWith("socks", ignoreCase = true)
            val login = u.rawUserInfo?.split(':', limit = 2)?.map { URLDecoder.decode(it.replace("+", "%2B"), "UTF-8") }
            val host = u.host?.removeSurrounding("[", "]")
            if (host.isNullOrEmpty()) null
            else ProxyAddress(socks, host, if (u.port > 0) u.port else if (socks) 1080 else 8080, login?.getOrNull(0)?.takeIf { it.isNotEmpty() }, login?.getOrNull(1))
        } catch (_: Exception) {
            null
        }
    }
}
