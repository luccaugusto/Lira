package dev.lira.playback

import dev.lira.data.db.TrackEntity
import kotlinx.coroutines.flow.StateFlow

/** The song the player is on, as the mini player and full player show it. */
data class NowPlaying(
    val trackId: String,
    val title: String,
    val artist: String,
    val album: String?,
    val albumId: String?,
    val imageItemId: String?,
    val imageTag: String?,
)

data class PlaybackState(
    val current: NowPlaying? = null,
    /** True while playing and while waiting to play (buffering), so the play/pause button doesn't flicker. */
    val isPlaying: Boolean = false,
    val isBuffering: Boolean = false,
    val positionMs: Long = 0,
    val durationMs: Long = 0,
    val hasNext: Boolean = false,
    /** Why playback stopped, in words for the user. */
    val error: String? = null,
)

/** Drives the platform's player. The UI never talks to the player directly. */
interface PlaybackController {
    val state: StateFlow<PlaybackState>

    /** Replaces what is playing with [tracks] and starts playing [startIndex]. */
    fun play(tracks: List<TrackEntity>, startIndex: Int = 0)

    fun togglePlayPause()

    fun next()

    /** Restarts the song when it is past its first 3 seconds, otherwise goes to the previous one. */
    fun previous()

    fun seekTo(positionMs: Long)
}
