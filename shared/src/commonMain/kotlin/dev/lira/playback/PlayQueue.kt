package dev.lira.playback

import kotlinx.serialization.Serializable
import kotlin.random.Random

@Serializable
enum class RepeatMode {
    Off, All, One;

    fun next(): RepeatMode = entries[(ordinal + 1) % entries.size]
}

/** One song in the queue. [uid] tells apart the same song queued twice. */
@Serializable
data class QueueEntry<out T>(val uid: Long, val item: T)

/**
 * The play queue as Spotify has it: songs added with "Add to queue" play first, in the order they were added,
 * then the rest of the album or playlist that was started (the source). Immutable: every change returns a new queue.
 */
@Serializable
data class PlayQueue<T>(
    /** What the source is called, for "Next from: …". */
    val sourceName: String? = null,
    /** The source's songs in their own order. */
    val source: List<QueueEntry<T>> = emptyList(),
    /** The order the source plays in, as indexes into [source]. In source order unless [shuffle] is on. */
    val order: List<Int> = emptyList(),
    /** Index in [order] of the source song reached last. It is the current song unless an added one is playing. */
    val position: Int = 0,
    /** Added songs still to play. */
    val added: List<QueueEntry<T>> = emptyList(),
    /** The added song playing now. */
    val playingAdded: QueueEntry<T>? = null,
    val shuffle: Boolean = false,
    val repeat: RepeatMode = RepeatMode.Off,
    val nextUid: Long = 0,
) {
    val current: QueueEntry<T>? get() = playingAdded ?: order.getOrNull(position)?.let(source::get)

    /** Source songs already played, oldest first. */
    val history: List<QueueEntry<T>>
        get() = order.subList(0, if (playingAdded != null) (position + 1).coerceAtMost(order.size) else position).map(source::get)

    /** Source songs still to play, the "Next from" part. */
    val upcoming: List<QueueEntry<T>> get() = order.drop(position + 1).map(source::get)

    /** Everything in play order, as the player gets it. */
    val flat: List<QueueEntry<T>> get() = history + listOfNotNull(current) + added + upcoming

    /** Index of [current] in [flat], or -1 when the queue is empty. */
    val currentIndex: Int get() = if (current == null) -1 else history.size

    val hasNext: Boolean get() = current != null && (added.isNotEmpty() || upcoming.isNotEmpty() || repeat != RepeatMode.Off)

    /** The first entry after the current one whose song matches [predicate], wrapping around when repeating all. */
    fun nextWhere(predicate: (T) -> Boolean): QueueEntry<T>? {
        if (current == null) return null
        val flat = flat
        val after = flat.drop(currentIndex + 1)
        val before = if (repeat == RepeatMode.All) flat.take(currentIndex) else emptyList()
        return (after + before).firstOrNull { predicate(it.item) }
    }

    /**
     * Replaces the source with [items], keeping the added songs. Starts at [startIndex], or at the first song;
     * with shuffle on, the rest are shuffled, and without [startIndex] the first song is random too.
     */
    fun start(items: List<T>, startIndex: Int?, sourceName: String?, random: Random = Random): PlayQueue<T> {
        if (items.isEmpty()) return this
        var uid = nextUid
        val source = items.map { QueueEntry(uid++, it) }
        val start = startIndex?.coerceIn(items.indices)
        return if (shuffle) {
            val first = start ?: random.nextInt(items.size)
            copy(sourceName = sourceName, source = source, order = listOf(first) + (items.indices - first).shuffled(random), position = 0)
        } else {
            copy(sourceName = sourceName, source = source, order = items.indices.toList(), position = start ?: 0)
        }.copy(playingAdded = null, nextUid = uid)
    }

    /** Adds [items] after the songs added before. With nothing loaded, the first of them becomes the current song. */
    fun add(items: List<T>): PlayQueue<T> {
        var uid = nextUid
        val queue = copy(added = added + items.map { QueueEntry(uid++, it) }, nextUid = uid)
        return if (current == null && queue.added.isNotEmpty()) {
            queue.copy(playingAdded = queue.added.first(), added = queue.added.drop(1))
        } else {
            queue
        }
    }

    /**
     * Makes the entry [uid] the current song. Added songs before it are dropped as skipped; going back to an
     * earlier source song puts the added song that was playing back at the front of the added songs.
     */
    fun moveTo(uid: Long): PlayQueue<T> {
        if (current?.uid == uid) return this
        val addedIndex = added.indexOfFirst { it.uid == uid }
        if (addedIndex >= 0) return copy(playingAdded = added[addedIndex], added = added.drop(addedIndex + 1))
        val orderIndex = order.indexOfFirst { source[it].uid == uid }
        if (orderIndex < 0) return this
        val requeued = if (playingAdded != null && orderIndex <= position) listOf(playingAdded) + added else added
        return copy(position = orderIndex, playingAdded = null, added = requeued)
    }

    /** Removes an added or upcoming song. The current song and the history stay. */
    fun remove(uid: Long): PlayQueue<T> {
        if (added.any { it.uid == uid }) return copy(added = added.filterNot { it.uid == uid })
        if (upcoming.none { it.uid == uid }) return this
        return mapEntries { if (it.uid == uid) null else it }
    }

    /** Moves an added song from index [from] to [to] of [added]. */
    fun moveAdded(from: Int, to: Int): PlayQueue<T> {
        if (from !in added.indices || to !in added.indices) return this
        return copy(added = added.move(from, to))
    }

    /** Moves an upcoming song from index [from] to [to] of [upcoming]. Without shuffle this changes the source order too. */
    fun moveUpcoming(from: Int, to: Int): PlayQueue<T> {
        val count = order.size - position - 1
        if (from !in 0 until count || to !in 0 until count) return this
        val base = position + 1
        // Without shuffle, order is the identity, so moving within the source keeps it so.
        return if (shuffle) copy(order = order.move(base + from, base + to)) else copy(source = source.move(base + from, base + to))
    }

    /** Shuffle on keeps the current song and shuffles all the others after it; off goes back to source order from there. */
    fun setShuffle(on: Boolean, random: Random = Random): PlayQueue<T> {
        if (on == shuffle) return this
        if (order.isEmpty()) return copy(shuffle = on)
        val anchor = order[position]
        return if (on) {
            copy(shuffle = true, order = listOf(anchor) + (source.indices - anchor).shuffled(random), position = 0)
        } else {
            copy(shuffle = false, order = source.indices.toList(), position = anchor)
        }
    }

    fun setRepeat(mode: RepeatMode): PlayQueue<T> = copy(repeat = mode)

    /**
     * Converts every song with [transform], dropping those it returns null for. When the current source song is
     * dropped, the next one takes its place.
     */
    fun <R> mapNotNull(transform: (T) -> R?): PlayQueue<R> = mapEntries { entry -> transform(entry.item)?.let { QueueEntry(entry.uid, it) } }

    private fun <R> mapEntries(transform: (QueueEntry<T>) -> QueueEntry<R>?): PlayQueue<R> {
        val newIndex = IntArray(source.size) { -1 }
        val newSource = ArrayList<QueueEntry<R>>(source.size)
        source.forEachIndexed { i, entry ->
            transform(entry)?.let {
                newIndex[i] = newSource.size
                newSource += it
            }
        }
        val mappedOrder = order.map { newIndex[it] }
        val newOrder = mappedOrder.filter { it >= 0 }
        val keptBefore = mappedOrder.take(position).count { it >= 0 }
        val newPlayingAdded = playingAdded?.let(transform)
        val currentKept = (mappedOrder.getOrNull(position) ?: -1) >= 0
        val newPosition = when {
            currentKept -> keptBefore
            playingAdded != null -> keptBefore - 1
            else -> keptBefore
        }.coerceIn(0, (newOrder.size - 1).coerceAtLeast(0))
        return PlayQueue(
            sourceName = sourceName,
            source = newSource,
            order = newOrder,
            position = newPosition,
            added = added.mapNotNull(transform),
            playingAdded = newPlayingAdded,
            shuffle = shuffle,
            repeat = repeat,
            nextUid = nextUid,
        )
    }
}

private fun <E> List<E>.move(from: Int, to: Int): List<E> = toMutableList().apply { add(to, removeAt(from)) }
