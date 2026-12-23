package dev.lira.data.jellyfin

import dev.lira.playback.PlayHistoryServer
import dev.lira.playback.PlayReport
import dev.lira.playback.PlayReportServer
import kotlinx.coroutines.withTimeoutOrNull
import org.jellyfin.sdk.api.client.exception.InvalidStatusException
import org.jellyfin.sdk.api.client.extensions.sessionApi
import org.jellyfin.sdk.api.client.extensions.userDataApi
import org.jellyfin.sdk.model.api.PlayMethod
import org.jellyfin.sdk.model.api.PlaybackOrder
import org.jellyfin.sdk.model.api.PlaybackProgressInfo
import org.jellyfin.sdk.model.api.PlaybackStartInfo
import org.jellyfin.sdk.model.api.PlaybackStopInfo
import org.jellyfin.sdk.model.api.RepeatMode
import java.io.IOException
import java.time.Instant
import java.time.LocalDateTime
import java.time.ZoneOffset
import java.util.UUID
import kotlin.time.Duration.Companion.seconds

/** Tells Jellyfin what this device plays and what was played while it couldn't be reached. */
class JellyfinPlayServer(private val client: JellyfinClient) : PlayReportServer, PlayHistoryServer {
    override suspend fun send(report: PlayReport) {
        val itemId = UUID.fromString(report.trackId)
        val ticks = report.positionMs * TICKS_PER_MS
        call {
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

    override suspend fun markPlayed(trackId: String, playedAt: Long) {
        // Jellyfin stores play dates in UTC; given a date, it also adds one to the play count.
        val date = LocalDateTime.ofInstant(Instant.ofEpochMilli(playedAt), ZoneOffset.UTC)
        try {
            call { client.api.userDataApi.markPlayedItem(itemId = UUID.fromString(trackId), datePlayed = date) }
        } catch (e: InvalidStatusException) {
            // The song was deleted from the server: nothing left to count.
            if (e.status != 404) throw e
        }
    }

    private suspend fun call(block: suspend () -> Unit) {
        withTimeoutOrNull(TIMEOUT) { onNetwork { block() } } ?: throw IOException("The server didn't answer.")
    }

    private companion object {
        const val TICKS_PER_MS = 10_000L
        val TIMEOUT = 15.seconds
    }
}
