package app.prism.mobile.feature.browser

import android.os.Bundle
import android.util.Base64
import org.json.JSONObject

/**
 * The state of a web view (where it was, back and forward) as text and back. The web view keeps
 * it as bytes in a bundle; what isn't bytes there isn't needed to restore a page.
 */
internal object WebState {
    /** Longer ones would slow down the saving of all tabs; the address is enough then. */
    const val LONGEST = 96 * 1024

    fun write(b: Bundle): String? {
        val o = JSONObject()
        for (k in b.keySet()) {
            @Suppress("DEPRECATION")
            val v = b.get(k)
            if (v is ByteArray) o.put(k, Base64.encodeToString(v, Base64.NO_WRAP))
        }
        if (o.length() == 0) return null
        return o.toString().takeIf { it.length <= LONGEST }
    }

    fun read(text: String?): Bundle? {
        if (text.isNullOrEmpty()) return null
        return runCatching {
            val o = JSONObject(text)
            Bundle().apply { for (k in o.keys()) putByteArray(k, Base64.decode(o.getString(k), Base64.NO_WRAP)) }
        }.getOrNull()?.takeIf { !it.isEmpty }
    }
}
