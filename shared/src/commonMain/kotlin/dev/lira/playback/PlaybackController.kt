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
    val positionMs: Long = 0,
    val durationMs: Long = 0,
    val hasNext: Boolean = false,
    val shuffle: Boolean = false,
    val repeat: RepeatMode = RepeatMode.Off,
    /** Why playback stopped, in words for the user. */
    val error: String? = null,
)

/** Drives the platform's player. The UI never talks to the player directly. */
interface PlaybackController {
    val state: StateFlow<PlaybackState>

    /**
     * Makes [tracks] the queue's source, called [sourceName] in "Next from", and starts playing [startIndex],
     * or the first song (a random one with shuffle on) when it is null.
     * Songs that can't play right now (see [Playability]) are left out; nothing plays when [startIndex]'s can't.
     */
    fun play(tracks: List<TrackEntity>, startIndex: Int?, sourceName: String)

    /** Turns shuffle on and plays [tracks] from a random song, as [play] does. */
    fun shuffle(tracks: List<TrackEntity>, sourceName: String)

    /** Adds the songs of [tracks] that can play right now to "Next in queue". */
    fun addToQueue(tracks: List<TrackEntity>)

    /** Plays the queue entry [uid]. */
    fun skipTo(uid: Long)

    fun togglePlayPause()

    fun next()

    /** Restarts the song when it is past its first 3 seconds, otherwise goes to the previous one. */
    fun previous()

    fun seekTo(positionMs: Long)

    fun toggleShuffle()

    /** Off, then all, then one. */
    fun cycleRepeat()
}
