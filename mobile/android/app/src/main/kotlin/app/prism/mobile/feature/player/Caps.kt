package app.prism.mobile.feature.player

import android.content.Context
import android.hardware.display.DisplayManager
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.os.Build
import android.util.Log
import android.view.Display
import app.prism.mobile.core.ffi.PlayerCaps
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** What this phone decodes smoothly. Asking takes tens of milliseconds, so it is done once and away from the screen. */
internal class Caps(private val context: Context) {
    private var codecs: PlayerCaps? = null

    suspend fun read(): PlayerCaps {
        val known = codecs ?: withContext(Dispatchers.Default) { ask() }.also { codecs = it }
        val m = context.resources.displayMetrics
        return known.copy(screen = minOf(m.widthPixels, m.heightPixels).toUInt(), hdr = known.hdr && screenHdr())
    }

    private fun ask(): PlayerCaps = try {
        val all = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.filter { !it.isEncoder }
        PlayerCaps(
            h264 = lines(all, "video/avc", 1080u), hevc = lines(all, "video/hevc", 0u), vp9 = lines(all, "video/x-vnd.on2.vp9", 720u), av1 = lines(all, "video/av01", 0u),
            opus = all.any { c -> c.supportedTypes.any { it.equals("audio/opus", true) } }, hdr = hdr(all), screen = 1080u,
        )
    } catch (e: RuntimeException) {
        // Some phones throw while listing their decoders. H.264 plays on all of them.
        Log.w("Prism", "the decoders can't be listed", e)
        PlayerCaps(h264 = 1080u, hevc = 0u, vp9 = 0u, av1 = 0u, opus = true, hdr = false, screen = 1080u)
    }

    /** The most lines decoded at 30 frames a second by a chip; a program manages [soft] at most. */
    private fun lines(all: List<MediaCodecInfo>, mime: String, soft: UInt): UInt = all.maxOfOrNull { codec ->
        val type = codec.supportedTypes.firstOrNull { it.equals(mime, true) } ?: return@maxOfOrNull 0u
        val video = try {
            codec.getCapabilitiesForType(type).videoCapabilities
        } catch (_: RuntimeException) {
            null
        } ?: return@maxOfOrNull 0u
        val most = SIZES.firstOrNull { (w, h) -> video.areSizeAndRateSupported(w, h, 30.0) }?.second?.toUInt() ?: 0u
        if (codec.isHardwareAccelerated) most else minOf(most, soft)
    } ?: 0u

    private fun hdr(all: List<MediaCodecInfo>) = all.any { codec ->
        codec.isHardwareAccelerated && codec.supportedTypes.any { type ->
            val wanted = when (type.lowercase()) {
                "video/x-vnd.on2.vp9" -> setOf(MediaCodecInfo.CodecProfileLevel.VP9Profile2HDR, MediaCodecInfo.CodecProfileLevel.VP9Profile2HDR10Plus)
                "video/av01" -> setOf(MediaCodecInfo.CodecProfileLevel.AV1ProfileMain10HDR10, MediaCodecInfo.CodecProfileLevel.AV1ProfileMain10HDR10Plus)
                else -> return@any false
            }
            runCatching { codec.getCapabilitiesForType(type).profileLevels.any { it.profile in wanted } }.getOrDefault(false)
        }
    }

    private fun screenHdr(): Boolean {
        val display = context.getSystemService(DisplayManager::class.java).getDisplay(Display.DEFAULT_DISPLAY) ?: return false
        return if (Build.VERSION.SDK_INT >= 34) display.isHdr && display.mode.supportedHdrTypes.isNotEmpty() else display.isHdr
    }

    private companion object {
        val SIZES = listOf(7680 to 4320, 3840 to 2160, 2560 to 1440, 1920 to 1080, 1280 to 720, 854 to 480, 640 to 360)
    }
}
