package app.prism.mobile.theme

import android.app.Activity
import android.content.Context
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.LocalActivity
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.foundation.text.selection.TextSelectionColors
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import app.prism.mobile.core.ffi.AppSettings
import app.prism.mobile.core.ffi.Motion as MotionSetting
import app.prism.mobile.core.ffi.Theme as ThemeSetting

/**
 * The settings that decide how the app looks. They are also kept beside the core
 * ([LookMemory]), so the very first frame is drawn right, before the core runs.
 */
@Immutable
data class Look(
    val theme: ThemeSetting = ThemeSetting.SYSTEM,
    val accent: String = "prism",
    val customAccent: String = "",
    val motion: MotionSetting = MotionSetting.SYSTEM,
    val glass: Boolean = true,
    val lightweight: Boolean = false,
    /** Percent, on top of the system's text size. */
    val scale: Int = 100,
    val compact: Boolean = false,
    val haptics: Boolean = true,
    val language: String = "",
) {
    companion object {
        fun of(s: AppSettings) = Look(
            theme = s.theme, accent = s.accent, customAccent = s.customAccent, motion = s.motion, glass = s.glass,
            lightweight = s.lightweight, scale = s.uiScale.toInt(), compact = s.compactRows, haptics = s.mobile.haptics, language = s.language,
        )
    }
}

/** Remembers the last [Look] in the app's preferences. */
class LookMemory(context: Context) {
    private val prefs = context.getSharedPreferences("look", Context.MODE_PRIVATE)

    fun read(): Look = Look(
        theme = enumOr(prefs.getString("theme", null), ThemeSetting.SYSTEM),
        accent = prefs.getString("accent", null) ?: "prism",
        customAccent = prefs.getString("customAccent", null) ?: "",
        motion = enumOr(prefs.getString("motion", null), MotionSetting.SYSTEM),
        glass = prefs.getBoolean("glass", true),
        lightweight = prefs.getBoolean("lightweight", false),
        scale = prefs.getInt("scale", 100),
        compact = prefs.getBoolean("compact", false),
        haptics = prefs.getBoolean("haptics", true),
        language = prefs.getString("language", null) ?: "",
    )

    fun write(l: Look) = prefs.edit()
        .putString("theme", l.theme.name).putString("accent", l.accent).putString("customAccent", l.customAccent)
        .putString("motion", l.motion.name).putBoolean("glass", l.glass).putBoolean("lightweight", l.lightweight)
        .putInt("scale", l.scale).putBoolean("compact", l.compact).putBoolean("haptics", l.haptics)
        .putString("language", l.language).apply()

    private inline fun <reified T : Enum<T>> enumOr(name: String?, or: T): T = enumValues<T>().firstOrNull { it.name == name } ?: or
}

/** Corner radii: larger than on the PC, as in the phone design. */
object Radii {
    val small = RoundedCornerShape(10.dp)
    val control = RoundedCornerShape(14.dp)
    val button = RoundedCornerShape(16.dp)
    val row = RoundedCornerShape(18.dp)
    val card = RoundedCornerShape(22.dp)
    val bar = RoundedCornerShape(26.dp)
    val sheet = RoundedCornerShape(topStart = 32.dp, topEnd = 32.dp)
    val dialog = RoundedCornerShape(28.dp)
    val pill = RoundedCornerShape(percent = 50)
}

internal val LocalColors = compositionLocalOf<PrismColors> { error("PrismTheme is missing") }
internal val LocalType = staticCompositionLocalOf { PrismType() }
val LocalLook = compositionLocalOf { Look() }

/** `Prism.colors.text`, `Prism.type.body`, `Prism.motion.fade()`: what screens are drawn with. */
object Prism {
    val colors: PrismColors @Composable @ReadOnlyComposable get() = LocalColors.current
    val type: PrismType @Composable @ReadOnlyComposable get() = LocalType.current
    val motion: Motion @Composable @ReadOnlyComposable get() = LocalMotion.current
    val haptics: Haptics @Composable @ReadOnlyComposable get() = LocalHaptics.current
}

/** @param saver the system's battery saver is on: nothing moves then. */
@Composable
fun PrismTheme(look: Look = Look(), saver: Boolean = false, content: @Composable () -> Unit) {
    val dark = when (look.theme) {
        ThemeSetting.SYSTEM -> isSystemInDarkTheme()
        ThemeSetting.DARK -> true
        ThemeSetting.LIGHT -> false
    }
    val colors = remember(dark, look.accent, look.customAccent, look.glass) { prismColors(dark, look.accent, look.customAccent, look.glass) }
    val context = LocalContext.current
    // It may be changed while the app waits behind the system's settings.
    val state by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    val systemStill = remember(context, state == Lifecycle.State.RESUMED) { Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }
    val motion = remember(look.motion, look.lightweight, saver, systemStill) {
        Motion(
            moves = !saver && !look.lightweight && when (look.motion) {
                MotionSetting.SYSTEM -> !systemStill
                MotionSetting.FULL -> true
                MotionSetting.REDUCED -> false
            },
            shadows = !look.lightweight,
        )
    }
    val view = LocalView.current
    val haptics = remember(view, look.haptics) { Haptics(view, look.haptics) }
    val type = remember { PrismType() }
    val density = LocalDensity.current
    // The app's own size adds to the system's, together up to twice the size:
    // with more, a line would hold a single word.
    val scaled = remember(density, look.scale) { Density(density.density, (density.fontScale * look.scale / 100f).coerceAtMost(maxOf(2f, density.fontScale))) }

    (LocalActivity.current as? ComponentActivity)?.let { SystemBars(it, dark) }
    MaterialTheme(colorScheme = remember(colors) { material(colors) }) {
        CompositionLocalProvider(
            LocalColors provides colors,
            LocalType provides type,
            LocalLook provides look,
            LocalMotion provides motion,
            LocalHaptics provides haptics,
            LocalDensity provides scaled,
            LocalContentColor provides colors.text,
            LocalTextStyle provides type.body,
            LocalTextSelectionColors provides TextSelectionColors(colors.accent, colors.accentSoft.copy(alpha = 0.35f)),
            content = content,
        )
    }
}

/** Dark or light icons in the status bar follow the app's theme, not the system's. */
@Composable
private fun SystemBars(activity: ComponentActivity, dark: Boolean) {
    LaunchedEffect(activity, dark) {
        val none = Color.Transparent.toArgb()
        val style = if (dark) SystemBarStyle.dark(none) else SystemBarStyle.light(none, none)
        activity.enableEdgeToEdge(style, style)
        activity.contrast(false)
    }
}

private fun Activity.contrast(on: Boolean) {
    @Suppress("DEPRECATION")
    window.isNavigationBarContrastEnforced = on
}

/** For the few Material pieces underneath (text selection, ripples). */
private fun material(c: PrismColors) = (if (c.dark) darkColorScheme() else lightColorScheme()).copy(
    primary = c.accentSolid, onPrimary = c.onAccent, background = c.canvas, onBackground = c.text,
    surface = c.raised, onSurface = c.text, onSurfaceVariant = c.text2, surfaceContainer = c.overlay,
    surfaceContainerHigh = c.overlay, error = c.danger, outline = c.line2, outlineVariant = c.line, secondary = c.accent,
)
