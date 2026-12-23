package dev.lira.playback

import kotlin.random.Random
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class PlayQueueTest {
    private val album = listOf("a", "b", "c", "d", "e")

    private val PlayQueue<String>.flatItems get() = flat.map { it.item }
    private val PlayQueue<String>.currentItem get() = current?.item
    private fun PlayQueue<String>.uidOf(item: String) = flat.first { it.item == item }.uid

    /** Follows the player to the next song, as the player does on its own. */
    private fun PlayQueue<String>.next() = moveTo(flat[currentIndex + 1].uid)
    private fun PlayQueue<String>.previous() = moveTo(flat[currentIndex - 1].uid)

    @Test
    fun startPlaysFromTheChosenSong() {
        val queue = PlayQueue<String>().start(album, 2, "Album")
        assertEquals("c", queue.currentItem)
        assertEquals(listOf("a", "b"), queue.history.map { it.item })
        assertEquals(listOf("d", "e"), queue.upcoming.map { it.item })
        assertEquals(2, queue.currentIndex)
    }

    @Test
    fun addedSongsPlayBeforeTheRestOfTheSourceInTheOrderAdded() {
        val queue = PlayQueue<String>().start(album, 0, "Album").add(listOf("x")).add(listOf("y"))
        assertEquals(listOf("a", "x", "y", "b", "c", "d", "e"), queue.flatItems)
    }

    @Test
    fun playingThroughAddedSongsConsumesThem() {
        var queue = PlayQueue<String>().start(album, 0, "Album").add(listOf("x", "y"))
        queue = queue.next()
        assertEquals("x", queue.currentItem)
        assertEquals(listOf("y"), queue.added.map { it.item })
        queue = queue.next().next()
        assertEquals("b", queue.currentItem)
        assertEquals(listOf("a", "b", "c", "d", "e"), queue.flatItems)
    }

    @Test
    fun startingANewSourceKeepsTheAddedSongs() {
        val queue = PlayQueue<String>().start(album, 0, "Album").add(listOf("x")).start(listOf("p", "q"), 0, "Playlist")
        assertEquals(listOf("p", "x", "q"), queue.flatItems)
        assertEquals("Playlist", queue.sourceName)
    }

    @Test
    fun startingANewSourceWhileAnAddedSongPlaysDropsThatSong() {
        val queue = PlayQueue<String>().start(album, 0, "Album").add(listOf("x", "y")).next()
            .start(listOf("p"), 0, "Playlist")
        assertEquals(listOf("p", "y"), queue.flatItems)
    }

    @Test
    fun goingBackFromAnAddedSongQueuesItAgain() {
        val queue = PlayQueue<String>().start(album, 0, "Album").add(listOf("x", "y")).next().previous()
        assertEquals("a", queue.currentItem)
        assertEquals(listOf("x", "y"), queue.added.map { it.item })
        assertEquals(listOf("a", "x", "y", "b", "c", "d", "e"), queue.flatItems)
    }

    @Test
    fun skippingToALaterAddedSongDropsTheOnesBeforeIt() {
        val queue = PlayQueue<String>().start(album, 0, "Album").add(listOf("x", "y", "z"))
        val skipped = queue.moveTo(queue.uidOf("y"))
        assertEquals("y", skipped.currentItem)
        assertEquals(listOf("z"), skipped.added.map { it.item })
    }

    @Test
    fun skippingToAnUpcomingSongKeepsTheAddedSongs() {
        val queue = PlayQueue<String>().start(album, 0, "Album").add(listOf("x"))
        val skipped = queue.moveTo(queue.uidOf("d"))
        assertEquals(listOf("a", "b", "c", "d", "x", "e"), skipped.flatItems)
    }

    @Test
    fun addingToAnEmptyQueueMakesTheSongCurrent() {
        val queue = PlayQueue<String>().add(listOf("x", "y"))
        assertEquals("x", queue.currentItem)
        assertEquals(listOf("x", "y"), queue.flatItems)
    }

    @Test
    fun theSameSongAddedTwiceIsTwoEntries() {
        val queue = PlayQueue<String>().start(album, 0, "Album").add(listOf("x", "x"))
        assertEquals(2, queue.added.map { it.uid }.distinct().size)
    }

    @Test
    fun removeDropsAddedAndUpcomingSongsButNotTheCurrentOne() {
        val queue = PlayQueue<String>().start(album, 1, "Album").add(listOf("x"))
        assertEquals(listOf("a", "b", "c", "d", "e"), queue.remove(queue.uidOf("x")).flatItems)
        assertEquals(listOf("a", "b", "x", "c", "e"), queue.remove(queue.uidOf("d")).flatItems)
        assertEquals(queue, queue.remove(queue.uidOf("b")))
        assertEquals(queue, queue.remove(queue.uidOf("a")))
    }

    @Test
    fun moveReordersAddedAndUpcomingSongs() {
        val queue = PlayQueue<String>().start(album, 1, "Album").add(listOf("x", "y"))
        assertEquals(listOf("a", "b", "y", "x", "c", "d", "e"), queue.moveAdded(1, 0).flatItems)
        assertEquals(listOf("a", "b", "x", "y", "d", "e", "c"), queue.moveUpcoming(0, 2).flatItems)
    }

    @Test
    fun reorderingWithoutShuffleSurvivesShuffleOnAndOff() {
        val queue = PlayQueue<String>().start(album, 0, "Album").moveUpcoming(3, 0)
        assertEquals(listOf("a", "e", "b", "c", "d"), queue.setShuffle(true, Random(1)).setShuffle(false).flatItems)
    }

    @Test
    fun shuffleOnKeepsTheCurrentSongAndShufflesAllTheOthersAfterIt() {
        val queue = PlayQueue<String>().start(album, 2, "Album").setShuffle(true, Random(7))
        assertEquals("c", queue.currentItem)
        assertEquals(0, queue.currentIndex)
        assertEquals(setOf("a", "b", "d", "e"), queue.upcoming.map { it.item }.toSet())
    }

    @Test
    fun shuffleOffReturnsToSourceOrderFromTheCurrentSong() {
        val queue = PlayQueue<String>().start(album, 0, "Album").setShuffle(true, Random(3)).next()
        val current = queue.currentItem
        val unshuffled = queue.setShuffle(false)
        assertEquals(current, unshuffled.currentItem)
        assertEquals(album, unshuffled.flatItems)
    }

    @Test
    fun shuffleLeavesAddedSongsInOrder() {
        val queue = PlayQueue<String>().start(album, 0, "Album").add(listOf("x", "y")).setShuffle(true, Random(5))
        assertEquals(listOf("x", "y"), queue.flatItems.subList(1, 3))
    }

    @Test
    fun startingWithShuffleOnPicksARandomFirstSong() {
        val firsts = (0 until 50).map { PlayQueue<String>(shuffle = true).start(album, null, "Album", Random(it)).currentItem }
        assertTrue(firsts.toSet().size > 1)
        val queue = PlayQueue<String>(shuffle = true).start(album, null, "Album", Random(11))
        assertEquals(album.toSet(), queue.flatItems.toSet())
        assertEquals(0, queue.currentIndex)
    }

    @Test
    fun startingAChosenSongWithShuffleOnPlaysItFirst() {
        val queue = PlayQueue<String>(shuffle = true).start(album, 3, "Album", Random(2))
        assertEquals("d", queue.currentItem)
        assertEquals(0, queue.currentIndex)
    }

    @Test
    fun shuffleIsAPermutation() {
        val items = (1..200).map(Int::toString)
        val queue = PlayQueue<String>().start(items, 0, "Songs").setShuffle(true, Random(42))
        assertEquals(items.sorted(), queue.flatItems.sorted())
        assertTrue(queue.flatItems != items)
    }

    @Test
    fun hasNextFollowsTheRepeatMode() {
        val last = PlayQueue<String>().start(album, 4, "Album")
        assertFalse(last.hasNext)
        assertTrue(last.setRepeat(RepeatMode.All).hasNext)
        assertTrue(last.add(listOf("x")).hasNext)
    }

    @Test
    fun repeatCyclesOffAllOne() {
        assertEquals(RepeatMode.All, RepeatMode.Off.next())
        assertEquals(RepeatMode.One, RepeatMode.All.next())
        assertEquals(RepeatMode.Off, RepeatMode.One.next())
    }

    @Test
    fun wrappingAroundWithRepeatAllRestartsTheSource() {
        val queue = PlayQueue<String>().start(album, 4, "Album").setRepeat(RepeatMode.All)
        val wrapped = queue.moveTo(queue.uidOf("a"))
        assertEquals("a", wrapped.currentItem)
        assertEquals(album, wrapped.flatItems)
    }

    @Test
    fun mapNotNullDropsMissingSongsAndKeepsTheCurrentOne() {
        val queue = PlayQueue<String>().start(album, 2, "Album").add(listOf("x"))
        val mapped = queue.mapNotNull { it.takeIf { item -> item != "b" && item != "d" } }
        assertEquals(listOf("a", "c", "x", "e"), mapped.flatItems)
        assertEquals("c", mapped.currentItem)
    }

    @Test
    fun whenTheCurrentSongIsDroppedTheNextOneTakesItsPlace() {
        val queue = PlayQueue<String>().start(album, 2, "Album")
        assertEquals("d", queue.mapNotNull { it.takeIf { item -> item != "c" } }.currentItem)
        assertNull(PlayQueue<String>().start(listOf("a"), 0, "Album").mapNotNull { null }.current)
    }

    @Test
    fun mapNotNullKeepsUidsSoTheSavedQueueMatchesThePlayer() {
        val queue = PlayQueue<String>().start(album, 0, "Album").add(listOf("x"))
        assertEquals(queue.flat.map { it.uid }, queue.mapNotNull { it.uppercase() }.flat.map { it.uid })
    }

    @Test
    fun nextWhereFindsTheFirstMatchAfterTheCurrentSong() {
        val queue = PlayQueue<String>().start(album, 1, "Album").add(listOf("x"))
        assertEquals("x", queue.nextWhere { true }?.item)
        assertEquals("d", queue.nextWhere { it == "d" || it == "e" }?.item)
    }

    @Test
    fun nextWhereSkipsTheCurrentSongAndDoesNotWrapWithoutRepeatAll() {
        val queue = PlayQueue<String>().start(album, 2, "Album")
        assertNull(queue.nextWhere { it == "a" || it == "c" })
        assertNull(queue.setRepeat(RepeatMode.One).nextWhere { it == "a" })
    }

    @Test
    fun nextWhereWrapsAroundWithRepeatAll() {
        val queue = PlayQueue<String>().start(album, 2, "Album").setRepeat(RepeatMode.All)
        assertEquals("b", queue.nextWhere { it == "b" }?.item)
        assertNull(queue.nextWhere { it == "c" })
    }
}
