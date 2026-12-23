package dev.lira.playback

import dev.lira.playback.PlayReport.Progress
import dev.lira.playback.PlayReport.Started
import dev.lira.playback.PlayReport.Stopped
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class PlayReportTrackerTest {
    private val tracker = PlayReportTracker(progressIntervalMs = 10_000)

    /** Starts song "a" and plays it up to [positionMs]. */
    private fun playA(positionMs: Long) {
        tracker.onSnapshot("a", 0, 60_000, isPaused = false, nowMs = 0)
        tracker.onSnapshot("a", positionMs, 60_000, isPaused = false, nowMs = positionMs)
    }

    @Test
    fun startingASongReportsStart() {
        assertEquals(listOf(Started("a", 0, isPaused = false)), tracker.onSnapshot("a", 0, 60_000, isPaused = false, nowMs = 0))
    }

    @Test
    fun changingSongStopsThePreviousAtItsLastPosition() {
        playA(4_000)
        assertEquals(
            listOf(Stopped("a", 4_000, 60_000), Started("b", 0, isPaused = false)),
            tracker.onSnapshot("b", 0, 30_000, isPaused = false, nowMs = 5_000),
        )
    }

    @Test
    fun progressIsReportedAtMostOncePerInterval() {
        tracker.onSnapshot("a", 0, 60_000, isPaused = false, nowMs = 0)
        assertEquals(emptyList(), tracker.onSnapshot("a", 5_000, 60_000, isPaused = false, nowMs = 5_000))
        assertEquals(listOf(Progress("a", 10_000, isPaused = false)), tracker.onSnapshot("a", 10_000, 60_000, isPaused = false, nowMs = 10_000))
        assertEquals(emptyList(), tracker.onSnapshot("a", 15_000, 60_000, isPaused = false, nowMs = 15_000))
    }

    @Test
    fun pausingAndResumingAreReportedRightAway() {
        tracker.onSnapshot("a", 0, 60_000, isPaused = false, nowMs = 0)
        assertEquals(listOf(Progress("a", 1_000, isPaused = true)), tracker.onSnapshot("a", 1_000, 60_000, isPaused = true, nowMs = 1_000))
        assertEquals(emptyList(), tracker.onSnapshot("a", 1_000, 60_000, isPaused = true, nowMs = 60_000))
        assertEquals(listOf(Progress("a", 1_000, isPaused = false)), tracker.onSnapshot("a", 1_000, 60_000, isPaused = false, nowMs = 61_000))
    }

    @Test
    fun stoppingPlaybackReportsStop() {
        playA(3_000)
        assertEquals(listOf(Stopped("a", 3_000, 60_000)), tracker.onSnapshot(null, 0, null, isPaused = true, nowMs = 4_000))
        assertEquals(emptyList(), tracker.onSnapshot(null, 0, null, isPaused = true, nowMs = 5_000))
    }

    @Test
    fun anEndedSongStopsAtItsEndRatherThanTheLastSnapshot() {
        tracker.onSnapshot("a", 55_000, 60_000, isPaused = false, nowMs = 0)
        assertEquals(listOf(Stopped("a", 60_000, 60_000)), tracker.onEnded(60_000))
        assertEquals(listOf(Started("b", 0, isPaused = false)), tracker.onSnapshot("b", 0, 30_000, isPaused = false, nowMs = 1_000))
    }

    @Test
    fun aRepeatedSongStartsANewPlay() {
        tracker.onSnapshot("a", 58_000, 60_000, isPaused = false, nowMs = 0)
        tracker.onEnded(60_000)
        assertEquals(listOf(Started("a", 0, isPaused = false)), tracker.onSnapshot("a", 0, 60_000, isPaused = false, nowMs = 1_000))
    }

    @Test
    fun endingWithNothingPlayingReportsNothing() {
        assertEquals(emptyList(), tracker.onEnded(1_000))
    }

    @Test
    fun aPlayCountsFromNinetyPercent() {
        assertTrue(Stopped("a", 54_000, 60_000).playedToEnd)
        assertFalse(Stopped("a", 53_999, 60_000).playedToEnd)
        assertFalse(Stopped("a", 60_000, null).playedToEnd)
    }
}
