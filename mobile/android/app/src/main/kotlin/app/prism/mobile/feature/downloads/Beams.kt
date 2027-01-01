package app.prism.mobile.feature.downloads

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.flowWithLifecycle
import app.prism.mobile.core.PrismStore
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.format.numbers
import app.prism.mobile.hero.Beam
import kotlin.math.roundToInt

/** The colour of each running download, the same beside the prism and in its detail. */
private val rays = mutableStateMapOf<String, Int>()

internal fun rayOf(id: String): Int = rays[id] ?: 0

/**
 * The beams of the running downloads. A beam stays the same object while its download runs, and
 * its colour doesn't change when another one ends.
 */
@Composable
fun rememberBeams(running: List<Item>, store: PrismStore): List<Beam> {
    val kept = remember { LinkedHashMap<String, Beam>() }
    val beams = remember(running.map { it.id }) {
        kept.keys.retainAll(running.mapTo(HashSet()) { it.id })
        running.map { item ->
            kept.getOrPut(item.id) {
                val used = kept.values.mapTo(HashSet()) { it.ray }
                Beam(item.id, rays[item.id]?.takeIf { it !in used } ?: (0..3).firstOrNull { it !in used } ?: 0, seen = item.id in rays)
            }
        }
    }
    LaunchedEffect(beams) {
        rays.keys.retainAll(beams.mapTo(HashSet()) { it.id })
        beams.forEach { rays[it.id] = it.ray }
    }
    beams.forEachIndexed { i, beam ->
        key(beam.id) {
            val item = running[i]
            val life = LocalLifecycleOwner.current
            SideEffect { beam.ended = item.status == Status.COMPLETED }
            LaunchedEffect(beam, item, life) {
                // Nobody sees them while the app is away.
                store.progress(beam.id).flowWithLifecycle(life.lifecycle).collect { p ->
                    val n = numbers(item, p)
                    // In steps that can be seen: each one builds the path of the beam again.
                    beam.fraction = n.fraction?.let { (it * 1000).roundToInt() / 1000f }
                        // Its last numbers go a moment before the news that it is done.
                        ?: if (item.status == Status.COMPLETED) 1f else if (p == null) beam.fraction else -1f
                    beam.speed = n.speed
                    beam.flowing = (p?.status ?: item.status) == Status.DOWNLOADING && n.speed > 0
                }
            }
        }
    }
    return beams
}
