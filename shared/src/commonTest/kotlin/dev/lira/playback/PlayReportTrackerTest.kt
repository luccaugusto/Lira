package dev.lira.playback

import dev.lira.playback.PlayReport.Progress
import dev.lira.playback.PlayReport.Started
import dev.lira.playback.PlayReport.Stopped
import kotlin.test.Test
import kotlin.test.assertEquals

class PlayReportTrackerTest {
    private val tracker = PlayReportTracker(progressIntervalMs = 10_000)

    @Test
    fun startingASongReportsStart() {
        assertEquals(listOf(Started("a", 0, isPaused = false)), tracker.onSnapshot("a", 0, isPaused = false, nowMs = 0))
    }

    @Test
    fun changingSongStopsThePreviousAtItsLastPosition() {
        tracker.onSnapshot("a", 0, isPaused = false, nowMs = 0)
        tracker.onSnapshot("a", 4_000, isPaused = false, nowMs = 4_000)
        assertEquals(
            listOf(Stopped("a", 4_000), Started("b", 0, isPaused = false)),
            tracker.onSnapshot("b", 0, isPaused = false, nowMs = 5_000),
        )
    }

    @Test
    fun progressIsReportedAtMostOncePerInterval() {
        tracker.onSnapshot("a", 0, isPaused = false, nowMs = 0)
        assertEquals(emptyList(), tracker.onSnapshot("a", 5_000, isPaused = false, nowMs = 5_000))
        assertEquals(listOf(Progress("a", 10_000, isPaused = false)), tracker.onSnapshot("a", 10_000, isPaused = false, nowMs = 10_000))
        assertEquals(emptyList(), tracker.onSnapshot("a", 15_000, isPaused = false, nowMs = 15_000))
    }

    @Test
    fun pausingAndResumingAreReportedRightAway() {
        tracker.onSnapshot("a", 0, isPaused = false, nowMs = 0)
        assertEquals(listOf(Progress("a", 1_000, isPaused = true)), tracker.onSnapshot("a", 1_000, isPaused = true, nowMs = 1_000))
        assertEquals(emptyList(), tracker.onSnapshot("a", 1_000, isPaused = true, nowMs = 60_000))
        assertEquals(listOf(Progress("a", 1_000, isPaused = false)), tracker.onSnapshot("a", 1_000, isPaused = false, nowMs = 61_000))
    }

    @Test
    fun stoppingPlaybackReportsStop() {
        tracker.onSnapshot("a", 0, isPaused = false, nowMs = 0)
        tracker.onSnapshot("a", 3_000, isPaused = false, nowMs = 3_000)
        assertEquals(listOf(Stopped("a", 3_000)), tracker.onSnapshot(null, 0, isPaused = true, nowMs = 4_000))
        assertEquals(emptyList(), tracker.onSnapshot(null, 0, isPaused = true, nowMs = 5_000))
    }
}
