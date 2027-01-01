package app.prism.mobile.feature.files

import java.io.File
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.CharacterCodingException
import java.nio.charset.Charset

/** One file in a ZIP. */
internal class Zipped(val name: String, val size: Long, val locked: Boolean)

/**
 * The files of a ZIP on this phone, from the list at its end; nothing of them is unpacked. The
 * system's own `ZipFile` refuses archives with a password, and those need it most to be told.
 * `null` when it is no whole ZIP: what is wrong then "Extract" says.
 */
internal fun zipList(file: File, most: Int): List<Zipped>? = runCatching {
    RandomAccessFile(file, "r").use { f ->
        val length = f.length()
        // The end record is 22 bytes and at most 64 KB of a note.
        val tail = ByteArray(minOf(length, 22L + 0xFFFF).toInt())
        f.seek(length - tail.size)
        f.readFully(tail)
        val end = little(tail)
        val at = (tail.size - 22 downTo 0).first { end.getInt(it) == 0x06054b50 }
        var from = end.getInt(at + 16).toLong() and 0xFFFFFFFFL
        var size = end.getInt(at + 12).toLong() and 0xFFFFFFFFL
        // Bigger than 4 GB: the real numbers are in a record before it.
        if (at >= 20 && end.getInt(at - 20) == 0x07064b50) {
            val big = ByteArray(56)
            f.seek(end.getLong(at - 12))
            f.readFully(big)
            size = little(big).getLong(40)
            from = little(big).getLong(48)
        }
        if (size !in 0..(32L shl 20) || from < 0) return@use null
        val all = ByteArray(size.toInt())
        f.seek(from)
        f.readFully(all)
        val b = little(all)
        val out = ArrayList<Zipped>()
        var p = 0
        while (p + 46 <= all.size && b.getInt(p) == 0x02014b50 && out.size < most) {
            val flags = b.getShort(p + 8).toInt()
            val name = b.getShort(p + 28).toInt() and 0xFFFF
            val extra = b.getShort(p + 30).toInt() and 0xFFFF
            val note = b.getShort(p + 32).toInt() and 0xFFFF
            var bytes = b.getInt(p + 24).toLong() and 0xFFFFFFFFL
            if (bytes == 0xFFFFFFFFL) bytes = real(b, p + 46 + name, extra) ?: 0
            val text = text(all, p + 46, name, flags and 0x800 != 0)
            if (!text.endsWith('/') && !text.endsWith('\\')) out += Zipped(text, bytes, flags and 1 != 0)
            p += 46 + name + extra + note
        }
        out
    }
}.getOrNull()

private fun little(bytes: ByteArray) = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)

/** The size of a file over 4 GB, from the extra field with the number 1. */
private fun real(b: ByteBuffer, from: Int, length: Int): Long? {
    var p = from
    while (p + 4 <= from + length) {
        val size = b.getShort(p + 2).toInt() and 0xFFFF
        if (b.getShort(p).toInt() == 1 && size >= 8) return b.getLong(p + 4)
        p += 4 + size
    }
    return null
}

/** Old archives don't say how their names are written: most are UTF-8 anyway. */
private fun text(all: ByteArray, from: Int, length: Int, utf8: Boolean): String {
    if (utf8) return String(all, from, length, Charsets.UTF_8)
    return try {
        Charsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(all, from, length)).toString()
    } catch (_: CharacterCodingException) {
        String(all, from, length, if (Charset.isSupported("IBM437")) Charset.forName("IBM437") else Charsets.ISO_8859_1)
    }
}
