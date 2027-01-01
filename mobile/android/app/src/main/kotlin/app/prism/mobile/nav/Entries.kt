package app.prism.mobile.nav

import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedContentTransitionScope
import androidx.compose.animation.ContentTransform
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.SeekableTransitionState
import androidx.compose.animation.core.rememberTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewmodel.compose.LocalViewModelStoreOwner
import app.prism.mobile.theme.Motion
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.CancellationException

/** Keeps the view models of opened screens over rotation; a closed screen's are cleared. */
internal class EntryStores : ViewModel() {
    private class Owner : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }

    private val owners = HashMap<Long, Owner>()

    /** The place that should draw an entry, and the one that does (see [EntryContent]). */
    val wanted = mutableStateMapOf<Long, Any>()
    val drawn = mutableStateMapOf<Long, Any>()

    fun of(id: Long): ViewModelStoreOwner = owners.getOrPut(id) { Owner() }

    fun keep(alive: Set<Long>) {
        val gone = owners.keys - alive
        for (id in gone) owners.remove(id)?.viewModelStore?.clear()
    }

    override fun onCleared() = keep(emptySet())
}

/**
 * Draws one entry with its own saved state and view models.
 *
 * When the window changes, a detail moves from a sheet to the second column while the sheet is
 * still leaving. Its state can live in one place only: the newer place takes it over as soon as
 * the older one has let go and saved it (two frames).
 */
@Composable
internal fun EntryContent(entry: Entry, screens: Screens, holder: SaveableStateHolder, stores: EntryStores) {
    val id = entry.id
    val here = remember(id) { Any().also { if (id !in stores.wanted) stores.wanted[id] = it } }
    DisposableEffect(here) {
        stores.wanted[id] = here
        onDispose { if (stores.wanted[id] === here) stores.wanted.remove(id) }
    }
    if (stores.wanted[id] !== here || (stores.drawn[id] ?: here) !== here) return
    DisposableEffect(here) {
        stores.drawn[id] = here
        onDispose { if (stores.drawn[id] === here) stores.drawn.remove(id) }
    }
    holder.SaveableStateProvider(id) {
        CompositionLocalProvider(LocalViewModelStoreOwner provides stores.of(entry.id), LocalEntry provides entry) {
            screens[entry.route.name].content(entry.route)
        }
    }
}

/**
 * Changes between screens: deeper comes from the right, back returns there, another tab only
 * fades. The system's back gesture drags the change along ([before] is what will show).
 */
@Composable
internal fun <T : Any> Scenes(
    current: T,
    before: T?,
    key: (T) -> Any,
    /** How deep a scene is, or `null` when the two aren't in one line (tabs). */
    depth: (T, T) -> Int?,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable (T) -> Unit,
) {
    val state = remember { SeekableTransitionState(current) }
    val transition = rememberTransition(state, label = "scenes")
    val motion = Prism.motion
    val back by rememberUpdatedState(onBack)
    var dragging by remember { mutableStateOf(false) }
    val seek = remember { mutableFloatStateOf(0f) }
    if (before != null) {
        PredictiveBackHandler { events ->
            try {
                events.collect {
                    dragging = true
                    seek.floatValue = it.progress
                }
                back()
            } catch (e: CancellationException) {
                seek.floatValue = 0f
                throw e
            } finally {
                dragging = false
            }
        }
    }
    LaunchedEffect(dragging, current, motion.moves) {
        if (dragging && before != null) {
            androidx.compose.runtime.snapshotFlow { seek.floatValue }.collect { if (motion.moves) state.seekTo(it, before) }
        } else {
            state.animateTo(current)
        }
    }
    transition.AnimatedContent(modifier, transitionSpec = { change(motion, depth(initialState, targetState)) }, contentKey = key) { scene ->
        content(scene)
    }
}

/** One screen is gone before the other one is seen: two texts never lie over each other. */
private fun <T> AnimatedContentTransitionScope<T>.change(motion: Motion, way: Int?): ContentTransform = when {
    way == null || way == 0 || !motion.moves -> fadeIn(tween(110, 60)) togetherWith fadeOut(tween(60))
    way > 0 -> (slideInHorizontally(motion.enter()) { it / 5 } + fadeIn(tween(150, 70))) togetherWith (slideOutHorizontally(motion.enter()) { -it / 12 } + fadeOut(tween(70)))
    else -> (slideInHorizontally(motion.enter()) { -it / 12 } + fadeIn(tween(150, 60))) togetherWith
        (slideOutHorizontally(motion.enter()) { it / 5 } + fadeOut(tween(80)) + scaleOut(motion.enter(), 0.96f))
}.apply { targetContentZIndex = (way ?: 0).toFloat() }
