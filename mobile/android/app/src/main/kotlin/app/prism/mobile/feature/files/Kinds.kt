package app.prism.mobile.feature.files

import android.webkit.MimeTypeMap

/** What a file is, by its name: decides who opens it and what can be done with it. */
enum class FileKind { Video, Music, Picture, Archive, App, Other }

private val VIDEO = setOf("mp4", "m4v", "mkv", "webm", "mov", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "mts", "m2ts", "3gp", "3g2", "ogv", "vob", "f4v", "asf", "rmvb")
private val MUSIC = setOf("mp3", "m4a", "aac", "flac", "wav", "ogg", "oga", "opus", "wma", "aif", "aiff", "alac", "ape", "wv", "m4b", "amr", "ac3", "mid", "mka", "weba")
private val PICTURE = setOf("jpg", "jpeg", "jfif", "png", "webp", "heic", "heif", "avif", "bmp", "gif")
private val ARCHIVE = setOf("zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "cbz", "cbr")

fun extension(name: String): String = name.substringAfterLast('.', "").lowercase()

fun kindOf(name: String): FileKind = when (extension(name)) {
    in VIDEO -> FileKind.Video
    in MUSIC -> FileKind.Music
    in PICTURE -> FileKind.Picture
    in ARCHIVE -> FileKind.Archive
    "apk" -> FileKind.App
    else -> FileKind.Other
}

/** What other apps are told the file is. */
fun mimeOf(name: String): String {
    val ext = extension(name)
    return MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: when (ext) {
        "mkv" -> "video/x-matroska"
        "opus" -> "audio/ogg"
        "weba" -> "audio/webm"
        "m4b" -> "audio/mp4"
        "avif" -> "image/avif"
        "apk" -> "application/vnd.android.package-archive"
        "epub" -> "application/epub+zip"
        "rar" -> "application/vnd.rar"
        "7z" -> "application/x-7z-compressed"
        else -> "*/*"
    }
}
