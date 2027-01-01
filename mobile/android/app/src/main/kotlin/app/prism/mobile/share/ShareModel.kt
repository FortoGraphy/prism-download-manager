package app.prism.mobile.share

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.prism.mobile.PrismApp
import app.prism.mobile.core.Actions
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Batch
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.ShareState
import app.prism.mobile.core.ffi.ShareUpdate
import app.prism.mobile.core.ffi.Start
import app.prism.mobile.i18n.tk
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.launch

private val NOTHING = tk("There is no link in what was shared.")

/** One "Share to Prism". The core and [Actions] do the work and go on even when this is gone. */
class ShareModel(private val app: PrismApp) : ViewModel() {
    sealed interface State {
        data object Working : State
        /** @param left How many of the shared files were of no use. */
        data class Done(val update: ShareUpdate, val left: Int = 0) : State

        /** Nothing reached the core. */
        data class Failed(val problem: Problem) : State

        /** Settled somewhere else, e.g. in the app: there is nothing to say. */
        data object Over : State
    }

    private val _state = MutableStateFlow<State>(State.Working)
    val state: StateFlow<State> = _state.asStateFlow()

    /** Which share the sheet is about: each has its own time on the screen. */
    var turn by mutableIntStateOf(0)
        private set
    private var following: Job? = null
    private var shared: Shared? = null
    private var left = 0

    /** Nothing was given to it yet: also after the system ended the app and made the sheet anew. */
    val empty get() = shared == null && _state.value == State.Working

    /** The core has it, so it isn't lost with the sheet. */
    val reached get() = _state.value is State.Done

    /** Made anew after the core already had it: the rest is among the cards at home. */
    fun over() {
        _state.value = State.Over
    }

    fun take(shared: Shared) {
        this.shared = shared
        turn++
        val text = shared.text
        if (shared.files.isNotEmpty() && !Shared.hasLink(text)) {
            follow { app.actions.shareFiles(shared.files).also { left = it.left }.updates }
        } else if (text.isNullOrBlank()) {
            following?.cancel()
            _state.value = State.Failed(Problem(Problem.plain(NOTHING), Fix.NONE))
        } else {
            follow { app.actions.share(text, shared.title, storage = true) }
        }
    }

    /** What failed is tried once more, not added a second time. */
    fun again() {
        // What came as a file has no share in the core: it is read again.
        val failed = (_state.value as? State.Done)?.update?.takeIf { it.id.isNotEmpty() }
        if (failed == null) shared?.let(::take) else follow { app.actions.shareAgain(failed.id) }
    }

    /** "Download 5 files" of a text with several links: all as they are, without opening the app. */
    fun all(batch: Batch) {
        val asked = _state.value
        follow {
            app.asks.storage()
            val items = app.core.call { it.batchConfirm(batch.id, batch.links.map { l -> l.url }, null, Start.Now, null) }
            flowOf(ShareUpdate((asked as? State.Done)?.update?.id.orEmpty(), "", ShareState.Started(items)))
        }
    }

    private fun follow(start: suspend () -> Flow<ShareUpdate>) {
        // A second share while the first is still read: the sheet belongs to the newer one, and
        // both are finished.
        following?.cancel()
        left = 0
        _state.value = State.Working
        following = viewModelScope.launch {
            try {
                start().collect { _state.value = State.Done(it, left) }
                if ((_state.value as? State.Done)?.update?.state.let { it == null || it is ShareState.Working }) _state.value = State.Over
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                _state.value = State.Failed(Problem.of(e))
            }
        }
    }

    companion object {
        val Factory = viewModelFactory { initializer { ShareModel(this[ViewModelProvider.AndroidViewModelFactory.APPLICATION_KEY] as PrismApp) } }
    }
}
