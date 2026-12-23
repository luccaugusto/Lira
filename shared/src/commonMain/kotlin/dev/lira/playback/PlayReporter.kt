package dev.lira.playback

import dev.lira.auth.SessionManager
import dev.lira.data.jellyfin.Connectivity
import dev.lira.data.jellyfin.JellyfinClient
import dev.lira.data.jellyfin.onNetwork
import dev.lira.sync.Account
import dev.lira.sync.account
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.jellyfin.sdk.api.client.extensions.sessionApi
import org.jellyfin.sdk.model.api.PlayMethod
import org.jellyfin.sdk.model.api.PlaybackOrder
import org.jellyfin.sdk.model.api.PlaybackProgressInfo
import org.jellyfin.sdk.model.api.PlaybackStartInfo
import org.jellyfin.sdk.model.api.PlaybackStopInfo
import org.jellyfin.sdk.model.api.RepeatMode
import java.util.UUID
import kotlin.time.Duration.Companion.seconds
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
    private var trackId: String? = null
    private var positionMs = 0L
    private var durationMs: Long? = null
    private var isPaused = false
    private var lastReportAtMs = 0L

    /** [trackId] is null when nothing is loaded or playback has ended. */
    fun onSnapshot(trackId: String?, positionMs: Long, durationMs: Long?, isPaused: Boolean, nowMs: Long): List<PlayReport> {
        val reports = buildList {
            val previous = this@PlayReportTracker.trackId
            if (trackId != previous) {
                if (previous != null) add(PlayReport.Stopped(previous, this@PlayReportTracker.positionMs, this@PlayReportTracker.durationMs))
                if (trackId != null) add(PlayReport.Started(trackId, positionMs, isPaused))
            } else if (trackId != null) {
                val due = !isPaused && nowMs - lastReportAtMs >= progressIntervalMs
                if (isPaused != this@PlayReportTracker.isPaused || due) add(PlayReport.Progress(trackId, positionMs, isPaused))
            }
        }
        if (reports.isNotEmpty()) lastReportAtMs = nowMs
        this.trackId = trackId
        this.positionMs = positionMs
        this.durationMs = durationMs
        this.isPaused = isPaused
        return reports
    }

    /**
     * The current song reached its end at [positionMs]. Snapshots come a few seconds apart, so the last one may be
     * short of the end. The next snapshot starts a new play, even of the same song.
     */
    fun onEnded(positionMs: Long): List<PlayReport> {
        val trackId = trackId ?: return emptyList()
        this.trackId = null
        return listOf(PlayReport.Stopped(trackId, positionMs, durationMs))
    }
}

/**
 * Tells the server what this device plays, for play counts, "recently played" and the server dashboard.
 * Reports are sent in order in the background. While offline, start and progress reports are dropped, and a song
 * played to the end goes to [PlayHistory] to be counted later. Call [update] and [ended] from one thread only.
 */
class PlayReporter(
    private val client: JellyfinClient,
    private val sessionManager: SessionManager,
    private val connectivity: Connectivity,
    private val history: PlayHistory,
) {
    private class Outgoing(val report: PlayReport, val account: Account, val atMs: Long)

    private val tracker = PlayReportTracker()
    private val clock = TimeSource.Monotonic.markNow()
    private val outbox = Channel<Outgoing>(Channel.UNLIMITED)

    init {
        CoroutineScope(SupervisorJob() + Dispatchers.IO).launch {
            for (outgoing in outbox) deliver(outgoing)
        }
    }

    fun update(trackId: String?, positionMs: Long, durationMs: Long?, isPaused: Boolean) =
        post(tracker.onSnapshot(trackId, positionMs, durationMs, isPaused, clock.elapsedNow().inWholeMilliseconds))

    /** The current song played to its end, at [positionMs]. */
    fun ended(positionMs: Long) = post(tracker.onEnded(positionMs))

    private fun post(reports: List<PlayReport>) {
        if (reports.isEmpty()) return
        val account = sessionManager.session?.account ?: return
        val now = Clock.System.now().toEpochMilliseconds()
        reports.forEach { outbox.trySend(Outgoing(it, account, now)) }
    }

    private suspend fun deliver(outgoing: Outgoing) {
        val report = outgoing.report
        val sent = connectivity.online.value && sessionManager.session?.account == outgoing.account && send(report)
        if (!sent && report is PlayReport.Stopped && report.playedToEnd) {
            history.record(outgoing.account, report.trackId, outgoing.atMs)
        }
    }

    private suspend fun send(report: PlayReport): Boolean {
        val itemId = UUID.fromString(report.trackId)
        val ticks = report.positionMs * TICKS_PER_MS
        return try {
            withTimeoutOrNull(SEND_TIMEOUT) {
                onNetwork {
                    when (report) {
                        is PlayReport.Started -> client.api.sessionApi.reportPlaybackStart(
                            PlaybackStartInfo(
                                itemId = itemId,
                                positionTicks = ticks,
                                isPaused = report.isPaused,
                                canSeek = true,
                                isMuted = false,
                                playMethod = PlayMethod.DIRECT_PLAY,
                                repeatMode = RepeatMode.REPEAT_NONE,
                                playbackOrder = PlaybackOrder.DEFAULT,
                            ),
                        )
                        is PlayReport.Progress -> client.api.sessionApi.reportPlaybackProgress(
                            PlaybackProgressInfo(
                                itemId = itemId,
                                positionTicks = ticks,
                                isPaused = report.isPaused,
                                canSeek = true,
                                isMuted = false,
                                playMethod = PlayMethod.DIRECT_PLAY,
                                repeatMode = RepeatMode.REPEAT_NONE,
                                playbackOrder = PlaybackOrder.DEFAULT,
                            ),
                        )
                        is PlayReport.Stopped -> client.api.sessionApi.reportPlaybackStopped(
                            PlaybackStopInfo(itemId = itemId, positionTicks = ticks, failed = false),
                        )
                    }
                }
                true
            } ?: false
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            false
        }
    }

    private companion object {
        const val TICKS_PER_MS = 10_000L
        val SEND_TIMEOUT = 15.seconds
    }
}
