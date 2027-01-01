package app.prism.mobile.i18n

import android.app.LocaleManager
import android.content.Context
import android.os.Build
import android.os.LocaleList
import android.util.Log
import androidx.annotation.RequiresApi
import app.prism.mobile.PrismApp
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject

/**
 * The phone's own languages, whatever Prism's is. From Android 13 on `LocaleList.getDefault()` begins
 * with the one of the app, and that has no country ("cs").
 */
fun phoneLanguages(context: Context): LocaleList =
    if (Build.VERSION.SDK_INT >= 33) context.getSystemService(LocaleManager::class.java).systemLocales else LocaleList.getDefault()

/**
 * From Android 13 on the phone's settings have a language for each app. That one and "Language" in
 * Prism are one choice: what the user changed last holds in both.
 */
class SystemLanguage(private val app: PrismApp) {
    private val prefs = app.getSharedPreferences("look", Context.MODE_PRIVATE)
    private val turns = MutableStateFlow(0)

    /** What both said when they agreed last. */
    private var agreed: String
        get() = prefs.getString("system", null).orEmpty()
        set(v) = prefs.edit().putString("system", v).apply()

    /** The language of the first frame, before the settings are read. */
    fun first(setting: String): String = if (Build.VERSION.SDK_INT < 33) setting else said().let { if (it == agreed) setting else it }

    /** The phone's settings may have changed. */
    fun changed() {
        turns.value++
    }

    fun watch() {
        if (Build.VERSION.SDK_INT < 33) return
        app.scope.launch {
            combine(app.store.settings.map { it?.language }.distinctUntilChanged(), turns, ::Pair).collect { agree() }
        }
    }

    @RequiresApi(33)
    private suspend fun agree() {
        val setting = app.store.settings.value?.language ?: return
        val phone = said()
        if (phone != agreed) {
            agreed = phone
            if (phone == setting) return
            app.core.told { it.setSetting("general.language", JSONObject.quote(phone)) }
            // Until it is known here, the old one would look like a new choice.
            withTimeoutOrNull(2000) { app.store.settings.first { it?.language == phone } }
        } else if (setting != phone) {
            agreed = setting
            tell(setting)
            // A phone that doesn't take it would look like a new choice the next time.
            agreed = said()
        }
    }

    /** `""` when the phone's settings leave it to the system. */
    @RequiresApi(33)
    private fun said(): String = try {
        val all = app.getSystemService(LocaleManager::class.java).applicationLocales
        if (all.isEmpty) "" else I18n.of(all[0].toLanguageTag()) ?: "en"
    } catch (e: RuntimeException) {
        Log.w("Prism", "the phone doesn't say the app's language", e)
        agreed
    }

    @RequiresApi(33)
    private fun tell(language: String) {
        try {
            app.getSystemService(LocaleManager::class.java).applicationLocales =
                if (language.isEmpty()) LocaleList.getEmptyLocaleList() else LocaleList.forLanguageTags(if (language == "zh") "zh-Hans" else language)
        } catch (e: RuntimeException) {
            Log.w("Prism", "the phone can't be told the app's language", e)
        }
    }
}
