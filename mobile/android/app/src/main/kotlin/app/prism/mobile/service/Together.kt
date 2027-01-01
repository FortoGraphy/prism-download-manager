package app.prism.mobile.service

/**
 * When finished files stop having a notification each and become one with their number. The system
 * takes at most fifty from an app and drops the rest: after a long list of links that would be
 * the question about mobile data or a failure.
 *
 * What is in the shade is asked of the system, so files swept away aren't counted again and the
 * number goes on after the app was closed. The system shows and removes with a delay, that is why
 * the last moments are remembered here.
 */
internal class Together(private val each: Int = 4, private val clock: () -> Long) {
    /** Instead of [cancel] there is one notification for [count] files. */
    data class Many(val count: Int, val cancel: List<Int>)

    private val own = LinkedHashMap<Int, Long>()
    private val gone = HashMap<Int, Long>()
    private var many = 0
    private var manyAt = 0L

    /** [shade]: the notifications of this kind that are shown, and for how many files each. Null = [id] has its own. */
    fun add(id: Int, joint: Int, shade: Map<Int, Int>): Many? {
        val now = clock()
        gone.values.removeAll { now - it > SOON }
        own.entries.removeAll { it.key !in shade && now - it.value > SOON }
        shade.keys.forEach { if (it != joint && it !in gone) own.putIfAbsent(it, now) }
        if (joint in shade) many = maxOf(many, shade.getValue(joint)) else if (now - manyAt > SOON) many = 0
        own.remove(id)
        gone.remove(id)
        if (many == 0 && own.size < each) {
            own[id] = now
            return null
        }
        val cancel = own.keys + id
        many += own.size + 1
        manyAt = now
        cancel.forEach { gone[it] = now }
        own.clear()
        return Many(many, cancel.toList())
    }

    private companion object {
        const val SOON = 3_000L
    }
}
