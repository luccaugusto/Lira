package dev.lira.playback

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class PlayabilityTest {
    private val downloaded = setOf("b", "d")
    private val songs = listOf("a", "b", "c", "d")

    @Test
    fun keepsOnlyPlayableSongsAndFollowsTheChosenOne() {
        assertEquals(listOf("b", "d") to 1, playableSlice(songs, 3) { it in downloaded })
    }

    @Test
    fun withoutAChosenSongKeepsThePlayableOnes() {
        assertEquals(listOf("b", "d") to null, playableSlice(songs, null) { it in downloaded })
    }

    @Test
    fun anUnplayableChosenSongPlaysNothing() {
        assertNull(playableSlice(songs, 2) { it in downloaded })
    }

    @Test
    fun nothingPlayablePlaysNothing() {
        assertNull(playableSlice(songs, null) { false })
    }
}
