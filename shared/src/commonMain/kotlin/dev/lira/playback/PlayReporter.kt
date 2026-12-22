package dev.lira.playback

import dev.lira.data.jellyfin.JellyfinClient
import dev.lira.data.jellyfin.onNetwork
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
import kotlin.time.TimeSource

sealed interface PlayReport {
    val trackId: String
    val positionMs: Long

    data class Started(override val trackId: String, override val positionMs: Long, val isPaused: Boolean) : PlayReport
    data class Progress(override val trackId: String, override val positionMs: Long, val isPaused: Boolean) : PlayReport
    data class Stopped(override val trackId: String, override val positionMs: Long) : PlayReport
}

/** Turns snapshots of the player into the start, progress and stop reports Jellyfin expects. */
class PlayReportTracker(private val progressIntervalMs: Long = 10_000) {
    private var trackId: String? = null
    private var positionMs = 0L
    private var isPaused = false
    private var lastReportAtMs = 0L

    /** [trackId] is null when nothing is loaded or playback has ended. */
    fun onSnapshot(trackId: String?, positionMs: Long, isPaused: Boolean, nowMs: Long): List<PlayReport> {
        val reports = buildList {
            val previous = this@PlayReportTracker.trackId
            if (trackId != previous) {
                if (previous != null) add(PlayReport.Stopped(previous, this@PlayReportTracker.positionMs))
                if (trackId != null) add(PlayReport.Started(trackId, positionMs, isPaused))
            } else if (trackId != null) {
                val due = !isPaused && nowMs - lastReportAtMs >= progressIntervalMs
                if (isPaused != this@PlayReportTracker.isPaused || due) add(PlayReport.Progress(trackId, positionMs, isPaused))
            }
        }
        if (reports.isNotEmpty()) lastReportAtMs = nowMs
        this.trackId = trackId
        this.positionMs = positionMs
        this.isPaused = isPaused
        return reports
    }
}

/**
 * Tells the server what this device plays, for play counts, "recently played" and the server dashboard.
 * Reports are sent in order in the background; ones that fail are dropped. Call [update] from one thread only.
 */
class PlayReporter(private val client: JellyfinClient) {
    private val tracker = PlayReportTracker()
    private val clock = TimeSource.Monotonic.markNow()
    private val outbox = Channel<PlayReport>(Channel.UNLIMITED)

    init {
        CoroutineScope(SupervisorJob() + Dispatchers.IO).launch {
            for (report in outbox) send(report)
        }
    }

    fun update(trackId: String?, positionMs: Long, isPaused: Boolean) {
        tracker.onSnapshot(trackId, positionMs, isPaused, clock.elapsedNow().inWholeMilliseconds).forEach(outbox::trySend)
    }

    private suspend fun send(report: PlayReport) {
        val itemId = UUID.fromString(report.trackId)
        val ticks = report.positionMs * TICKS_PER_MS
        try {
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
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            // Offline or signed out: the report is dropped.
        }
    }

    private companion object {
        const val TICKS_PER_MS = 10_000L
        val SEND_TIMEOUT = 15.seconds
    }
}
