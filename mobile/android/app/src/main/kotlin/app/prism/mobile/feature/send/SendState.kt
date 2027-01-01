package app.prism.mobile.feature.send

import androidx.compose.runtime.Immutable
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Device
import app.prism.mobile.core.ffi.SendHistory
import app.prism.mobile.core.ffi.SendRequest
import app.prism.mobile.core.ffi.SendSnapshot
import app.prism.mobile.core.ffi.SendState
import app.prism.mobile.core.ffi.SendStatus
import app.prism.mobile.core.ffi.SendUpdate
import app.prism.mobile.core.ffi.Transfer

/** What Prism Send asks the user, wherever in the app they are. */
sealed interface Question {
    val id: String

    /** Somebody wants to send something. Nothing is saved before a yes. */
    data class Coming(val request: SendRequest) : Question {
        override val id get() = "request.${request.id}"
    }

    data class Pin(val transfer: String, val device: String, val wrong: Boolean) : Question {
        override val id get() = "pin.$transfer"
    }

    /** A text that came after a yes. */
    data class Message(val request: String, val device: String, val text: String) : Question {
        override val id get() = "message.$request"
    }
}

/** Files the user picked in another app are being copied here, so that they can be sent. */
@Immutable
data class Copying(val id: Long, val device: String, val count: Int, val done: Long, val total: Long?)

/** Everything the screens of Prism Send show. */
@Immutable
data class Sent(
    val phase: Phase = Phase.Off,
    /** Why it couldn't start. */
    val problem: Problem? = null,
    val status: SendStatus? = null,
    val devices: List<Device> = emptyList(),
    /** Counts the looks around; the light of the radar goes on with each. */
    val round: Int = 0,
    /** Running ones and those that have just ended, the newest first. */
    val transfers: List<Transfer> = emptyList(),
    val copying: List<Copying> = emptyList(),
    val history: List<SendHistory> = emptyList(),
    val questions: List<Question> = emptyList(),
    /** Ended transfers the user has put away. */
    val away: Set<String> = emptySet(),
) {
    enum class Phase { Off, Starting, On, Failed }

    /** Something that must not be cut off when the app goes out of sight. */
    val busy: Boolean get() = copying.isNotEmpty() || questions.any { it !is Question.Message } || transfers.any { !it.over }

    /** How much of everything that comes or goes has arrived, for the ring on the tab; `null` when nothing does. */
    val part: Float? get() {
        val run = transfers.filter { !it.over && it.state == SendState.SENDING }
        if (run.isEmpty()) return null
        val total = run.sumOf { it.total.toDouble() }
        return if (total <= 0) 0f else (run.sumOf { it.done.toDouble() } / total).toFloat().coerceIn(0f, 1f)
    }

    fun running(device: Device): Transfer? = transfers.firstOrNull { !it.over && it.device == device.name }

    fun with(s: SendSnapshot) = copy(
        status = s.status, devices = s.devices, history = s.history,
        transfers = s.transfers.filter { it.id !in away }.sortedByDescending { it.startedAt },
        // An answered or withdrawn request isn't in the snapshot; texts and PINs are only here.
        questions = questions.filter { it !is Question.Coming || it.request.id == s.request?.id && it.request == s.request }
            .let { q -> s.request?.takeIf { r -> q.none { it is Question.Coming } }?.let { listOf(Question.Coming(it)) + q } ?: q },
    )

    fun with(u: SendUpdate): Sent = when (u) {
        is SendUpdate.Snapshot -> with(u.snapshot)
        is SendUpdate.Status -> copy(status = u.status)
        is SendUpdate.Devices -> copy(devices = u.devices)
        is SendUpdate.History -> copy(history = u.history)
        is SendUpdate.Request -> ask(Question.Coming(u.request))
        is SendUpdate.RequestClosed -> answered("request.${u.id}")
        is SendUpdate.Message -> ask(Question.Message(u.id, u.device, u.text))
        is SendUpdate.NeedPin -> ask(Question.Pin(u.transfer, u.device, u.wrong))
        is SendUpdate.Received -> this
        is SendUpdate.Transfer -> with(u.transfer)
    }

    private fun with(t: Transfer): Sent {
        if (t.id in away) return this
        val known = transfers.any { it.id == t.id }
        val next = copy(transfers = if (known) transfers.map { if (it.id == t.id) t else it } else listOf(t) + transfers)
        return if (t.state == SendState.NEED_PIN) next else next.answered("pin.${t.id}")
    }

    /** The same question again (a wrong PIN) replaces the first one. */
    private fun ask(q: Question) = copy(questions = if (questions.any { it.id == q.id }) questions.map { if (it.id == q.id) q else it } else questions + q)

    fun answered(id: String) = if (questions.none { it.id == id }) this else copy(questions = questions.filter { it.id != id })

    fun put(id: String) = copy(transfers = transfers.filter { it.id != id }, away = away + id)

    /** Prism Send has ended; what was sent and received is still known. */
    /** A text that came stays until it is read. */
    fun off() = Sent(history = history, questions = questions.filterIsInstance<Question.Message>(), status = status?.copy(running = false, scanning = false), transfers = transfers.filter { it.over }, away = away)
}
