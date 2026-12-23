package dev.lira.playback

import dev.lira.auth.Account
import dev.lira.util.ignoringFailures
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlin.time.Clock
import kotlin.time.TimeSource

sealed interface PlayReport {
    val trackId: String
    val positionMs: Long

    data class Started(override val trackId: String, override val positionMs: Long, val isPaused: Boolean) : PlayReport
    data class Progress(override val trackId: String, override val positionMs: Long, val isPaused: Boolean) : PlayReport
    data class Stopped(override val trackId: String, override val positionMs: Long, val durationMs: Long?) : PlayReport {
        /** Whether the play counts as played, by Jellyfin's default rule: past 90% of the song. */
        val playedToEnd: Boolean get() = durationMs != null && durationMs > 0 && positionMs >= durationMs * PLAYED_FRACTION
    }
}

private const val PLAYED_FRACTION = 0.9

/** Turns snapshots of the player into the start, progress and stop reports Jellyfin expects. */
class PlayReportTracker(private val progressIntervalMs: Long = 10_000) {
    private var lastTrackId: String? = null
    private var lastPositionMs = 0L
    private var lastDurationMs: Long? = null
    private var lastPaused = false
    private var lastReportAtMs = 0L

    /** [trackId] is null when nothing is loaded or playback has ended. */
    fun onSnapshot(trackId: String?, positionMs: Long, durationMs: Long?, isPaused: Boolean, nowMs: Long): List<PlayReport> {
        val reports = buildList {
            val previous = lastTrackId
            if (trackId != previous) {
                if (previous != null) add(PlayReport.Stopped(previous, lastPositionMs, lastDurationMs))
                if (trackId != null) add(PlayReport.Started(trackId, positionMs, isPaused))
            } else if (trackId != null) {
                val due = !isPaused && nowMs - lastReportAtMs >= progressIntervalMs
                if (isPaused != lastPaused || due) add(PlayReport.Progress(trackId, positionMs, isPaused))
            }
        }
        if (reports.isNotEmpty()) lastReportAtMs = nowMs
        lastTrackId = trackId
        lastPositionMs = positionMs
        lastDurationMs = durationMs
        lastPaused = isPaused
        return reports
    }

    /**
     * The current song reached its end at [positionMs]. Snapshots come a few seconds apart, so the last one may be
     * short of the end. The next snapshot starts a new play, even of the same song.
     */
    fun onEnded(positionMs: Long): List<PlayReport> {
        val trackId = lastTrackId ?: return emptyList()
        lastTrackId = null
        return listOf(PlayReport.Stopped(trackId, positionMs, lastDurationMs))
    }
}

/** Where play reports go. */
interface PlayReportServer {
    /** Throws when the report wasn't sent. */
    suspend fun send(report: PlayReport)
}

/**
 * Tells the server what this device plays, for play counts, "recently played" and the server dashboard.
 * Reports are sent in order on [scope]. While offline, start and progress reports are dropped, and a song played to
 * the end goes to [PlayHistory] to be counted later. Call [update] and [ended] from one thread only.
 */
class PlayReporter(
    private val server: PlayReportServer,
    private val history: PlayHistory,
    private val account: StateFlow<Account?>,
    private val online: StateFlow<Boolean>,
    scope: CoroutineScope,
) {
    private class Outgoing(val report: PlayReport, val account: Account, val atMs: Long)

    private val tracker = PlayReportTracker()
    private val clock = TimeSource.Monotonic.markNow()
    private val outbox = Channel<Outgoing>(Channel.UNLIMITED)

    init {
        scope.launch {
            for (outgoing in outbox) deliver(outgoing)
        }
    }

    fun update(trackId: String?, positionMs: Long, durationMs: Long?, isPaused: Boolean) =
        post(tracker.onSnapshot(trackId, positionMs, durationMs, isPaused, clock.elapsedNow().inWholeMilliseconds))

    /** The current song played to its end, at [positionMs]. */
    fun ended(positionMs: Long) = post(tracker.onEnded(positionMs))

    private fun post(reports: List<PlayReport>) {
        if (reports.isEmpty()) return
        val account = account.value ?: return
        val now = Clock.System.now().toEpochMilliseconds()
        reports.forEach { outbox.trySend(Outgoing(it, account, now)) }
    }

    private suspend fun deliver(outgoing: Outgoing) {
        val report = outgoing.report
        val sent = online.value && account.value == outgoing.account && ignoringFailures { server.send(report) } != null
        if (!sent && report is PlayReport.Stopped && report.playedToEnd) {
            history.record(outgoing.account, report.trackId, outgoing.atMs)
        }
    }
}
