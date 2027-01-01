package app.prism.mobile.feature.onboarding

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.Text
import app.prism.mobile.feature.settings.NotReady
import app.prism.mobile.feature.settings.SettingRow
import app.prism.mobile.feature.settings.SettingsState
import app.prism.mobile.feature.settings.rememberActions
import app.prism.mobile.feature.settings.rememberSettings
import app.prism.mobile.feature.settings.rememberValues
import app.prism.mobile.hero.Beam
import app.prism.mobile.hero.PrismHero
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private const val STEPS = 3

/**
 * The first start: what Prism does, how to share into it, and how it should look. Every step can
 * be skipped, and nothing is asked for: permissions come when something needs them.
 */
@Composable
internal fun WelcomeScreen() {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val scope = rememberCoroutineScope()
    val motion = Prism.motion
    val pager = rememberPagerState { STEPS }
    val at = pager.currentPage

    fun finish() {
        WelcomeMemory(app).done = true
        SettingsState.of(app).set("onboardingDone", true)
        nav.close(entry)
    }
    fun go(to: Int) = scope.launch { if (motion.moves) pager.animateScrollToPage(to) else pager.scrollToPage(to) }
    // Back goes through the steps; from the first one it means "I don't need this".
    BackHandler { if (at > 0) go(at - 1) else finish() }

    Column(Modifier.fillMaxSize().testTag("welcome").windowInsetsPadding(WindowInsets.safeDrawing), horizontalAlignment = Alignment.CenterHorizontally) {
        Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 12.dp), Arrangement.End, Alignment.CenterVertically) {
            if (at < STEPS - 1) PrismButton(t("Skip"), { finish() }, Modifier.testTag("welcome.skip"), ButtonKind.Ghost, small = true)
        }
        HorizontalPager(pager, Modifier.weight(1f).fillMaxWidth(), beyondViewportPageCount = 0) { page ->
            BoxWithConstraints(Modifier.fillMaxSize()) {
                Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).heightIn(min = maxHeight), Arrangement.Center, Alignment.CenterHorizontally) {
                    Column(Modifier.widthIn(max = 460.dp).fillMaxWidth().padding(bottom = 16.dp)) {
                        when (page) {
                            0 -> First(pager.settledPage == 0)
                            1 -> Sharing(pager.settledPage == 1)
                            else -> Yours()
                        }
                    }
                }
            }
        }
        Column(Modifier.widthIn(max = 460.dp).fillMaxWidth().padding(horizontal = 20.dp).padding(top = 8.dp, bottom = 16.dp), Arrangement.spacedBy(16.dp), Alignment.CenterHorizontally) {
            Dots(at)
            PrismButton(if (at == STEPS - 1) t("Get started") else t("Continue"), { if (at == STEPS - 1) finish() else go(at + 1) }, Modifier.fillMaxWidth().testTag("welcome.next"))
        }
    }
}

@Composable
private fun Dots(at: Int) {
    val c = Prism.colors
    val name = t("Step {step} of {count}", "step" to at + 1, "count" to STEPS)
    Row(Modifier.clearAndSetSemantics { contentDescription = name }, Arrangement.spacedBy(7.dp), Alignment.CenterVertically) {
        repeat(STEPS) { i ->
            val on by animateFloatAsState(if (i == at) 1f else 0f, Prism.motion.move(), label = "dot")
            Box(Modifier.height(7.dp).width(7.dp + 15.dp * on).background(androidx.compose.ui.graphics.lerp(c.line2, c.accentSolid, on), Radii.pill))
        }
    }
}

private val SKILLS = listOf(
    Skill("video", tk("Videos and music"), tk("From the web, in the quality you pick")),
    Skill("download", tk("Files of any size"), tk("Fast, and they go on after a lost connection")),
    Skill("torrent", tk("Torrents and magnet links"), tk("Pick only the files you want")),
    Skill("send", tk("Files between devices"), tk("Prism Send, straight over your Wi-Fi")),
)

/** The prism lights up: one beam after another, each ends under what Prism can do. */
@Composable
private fun First(here: Boolean) {
    val moves = Prism.motion.moves
    val beams = remember { SKILLS.mapIndexed { i, s -> Beam(s.icon, i).apply { fraction = 1f; speed = 6_000_000 } } }
    // Kept, so they don't shoot out again when this step comes back or the phone turns.
    var lit by rememberSaveable { mutableIntStateOf(0) }
    LaunchedEffect(here, moves) {
        if (!moves) lit = beams.size
        if (!here) return@LaunchedEffect
        delay(250)
        while (lit < beams.size) {
            lit++
            delay(170)
        }
    }
    LaunchedEffect(lit) { beams.forEachIndexed { i, b -> b.flowing = i < lit } }
    // As tall from the start as with all its beams, or the picture would move while they come.
    PrismHero(
        beams.take(lit), modifier = Modifier.heightIn(min = 530.dp),
        speed = {
            Column {
                Text(t("Welcome to Prism").tied(), Modifier.semantics { heading() }, style = Prism.type.h1)
                Text(t("Everything you download, in one place.").tied(), Modifier.padding(top = 4.dp, end = 8.dp), style = Prism.type.body, color = Prism.colors.text2)
            }
        },
    ) { i ->
        val s = SKILLS[i]
        Row(Modifier.fillMaxWidth().padding(end = 20.dp).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Icon(s.icon, null, size = 24.dp, tint = Prism.colors.ray(i))
            Column {
                Text(t(s.title), style = Prism.type.bodyStrong)
                Text(t(s.detail), style = Prism.type.small, color = Prism.colors.text2)
            }
        }
    }
}

@Composable
private fun Sharing(here: Boolean) {
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        ShareDemo(here, Modifier.padding(top = 8.dp))
        Title(t("Share to Prism"), t("In any app tap Share and pick Prism. Links, videos and torrents start downloading, and you stay where you were."))
        Text(
            t("You can also paste a link with the plus button, or open the page in Prism Browser.").tied(),
            Modifier.padding(top = 12.dp), style = Prism.type.small, color = Prism.colors.text3, align = TextAlign.Center,
        )
    }
}

@Composable
private fun Title(title: String, text: String) {
    Text(title.tied(), Modifier.padding(top = 24.dp).semantics { heading() }, style = Prism.type.h1, align = TextAlign.Center)
    Text(text.tied(), Modifier.padding(top = 8.dp), style = Prism.type.body, color = Prism.colors.text2, align = TextAlign.Center)
}

private val LOOK = listOf("appearance.theme", "appearance.accent", "general.language")

/** The same rows as in Settings: a tap changes the whole app at once. */
@Composable
private fun Yours() {
    val state = rememberSettings()
    val values = rememberValues()
    val actions = rememberActions()
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.padding(top = 24.dp).size(72.dp).background(Prism.colors.accentSoft, Radii.card), Alignment.Center) { Icon("sun", null, size = 34.dp, tint = Prism.colors.accent) }
        Title(t("Make it yours"), t("Everything changes right away. You can come back to it in Settings."))
        val rows = LOOK.mapNotNull { state.row(it) }
        if (values == null || rows.isEmpty()) NotReady() else Card(Modifier.padding(top = 24.dp)) {
            rows.forEachIndexed { i, r ->
                key(r.path) {
                    if (i > 0) Divider()
                    SettingRow(r, values, false, actions)
                }
            }
        }
    }
}

/** Czech never ends a line with a preposition of one letter. */
internal fun String.tied() = replace(Regex("(?<=[ (][ksvzouaiKSVZOUAI]) "), "\u00a0")
