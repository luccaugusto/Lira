package dev.lira.android.playback

import android.app.PendingIntent
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.datasource.ResolvingDataSource
import androidx.media3.datasource.cache.CacheDataSource
import androidx.media3.datasource.cache.SimpleCache
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.extractor.DefaultExtractorsFactory
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.SettableFuture
import dev.lira.BuildConfig
import dev.lira.android.MainActivity
import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import dev.lira.data.db.TrackEntity
import dev.lira.data.jellyfin.Artwork
import dev.lira.data.jellyfin.StreamUrls
import dev.lira.downloads.Downloads
import dev.lira.playback.PlayQueue
import dev.lira.playback.PlayReporter
import dev.lira.playback.Playability
import dev.lira.playback.QueueEntry
import dev.lira.playback.QueueManager
import dev.lira.playback.RepeatMode
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.koin.core.component.KoinComponent
import org.koin.core.component.inject
import kotlin.time.Duration.Companion.seconds

/**
 * Plays music in a foreground service, so it keeps going with the app closed. The media session gives the
 * notification, lock-screen and headset controls; audio focus pauses for calls and unplugged headphones pause it.
 *
 * The player's song list mirrors [QueueManager]: it is rebuilt from the queue whenever the queue changes, and when
 * the player moves to another song on its own, the queue follows. The player's own shuffle is never used.
 */
class PlaybackService : MediaSessionService(), KoinComponent {
    private val streamUrls: StreamUrls by inject()
    private val cache: SimpleCache by inject()
    private val reporter: PlayReporter by inject()
    private val sessionManager: SessionManager by inject()
    private val queue: QueueManager by inject()
    private val artwork: Artwork by inject()
    private val downloads: Downloads by inject()
    private val playability: Playability by inject()

    // Immediate, so a queue change is on the player before any command sent after it.
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var session: MediaSession? = null
    private var progressTicker: Job? = null

    override fun onCreate() {
        super.onCreate()
        val player = ExoPlayer.Builder(this)
            .setMediaSourceFactory(
                // Converted downloads are ADTS AAC, which is only seekable as constant bitrate.
                DefaultMediaSourceFactory(dataSourceFactory(), DefaultExtractorsFactory().setConstantBitrateSeekingEnabled(true)),
            )
            .setAudioAttributes(
                AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(),
                /* handleAudioFocus = */ true,
            )
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()

        session = MediaSession.Builder(this, player)
            .setCallback(SessionCallback())
            .setSessionActivity(
                PendingIntent.getActivity(
                    this,
                    0,
                    Intent(this, MainActivity::class.java),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                ),
            )
            .build()

        player.addListener(object : Player.Listener {
            override fun onEvents(player: Player, events: Player.Events) = report(player)

            override fun onPositionDiscontinuity(oldPosition: Player.PositionInfo, newPosition: Player.PositionInfo, reason: Int) {
                if (reason == Player.DISCONTINUITY_REASON_AUTO_TRANSITION) reporter.ended(oldPosition.positionMs)
            }

            override fun onPlaybackStateChanged(playbackState: Int) {
                if (playbackState == Player.STATE_ENDED) reporter.ended(player.currentPosition)
            }

            override fun onPlayerError(error: PlaybackException) {
                if (error.errorCode in IO_ERRORS) scope.launch { skipOfflineSongs(player) }
            }

            override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
                mediaItem?.mediaId?.toLongOrNull()?.let(queue::moveTo)
            }

            override fun onRepeatModeChanged(repeatMode: Int) = queue.setRepeat(repeatMode.toRepeatMode())

            override fun onShuffleModeEnabledChanged(shuffleModeEnabled: Boolean) {
                if (!shuffleModeEnabled) return
                player.shuffleModeEnabled = false
                queue.setShuffle(!queue.queue.value.shuffle)
            }

            override fun onIsPlayingChanged(isPlaying: Boolean) {
                progressTicker?.cancel()
                queue.savePosition(player.currentPosition)
                progressTicker = if (isPlaying) {
                    scope.launch {
                        while (true) {
                            delay(PROGRESS_TICK)
                            report(player)
                            queue.savePosition(player.currentPosition)
                        }
                    }
                } else {
                    null
                }
            }
        })
        scope.launch {
            // Started by a media button with the app closed: nothing has restored the account yet.
            if (sessionManager.state.value == AuthState.Loading) sessionManager.restore()
        }
        scope.launch { queue.queue.collect { apply(player, it) } }
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        if (!isPlaybackOngoing) pauseAllPlayersAndStopSelf()
    }

    override fun onDestroy() {
        session?.run {
            reporter.update(trackId = null, positionMs = player.currentPosition, durationMs = null, isPaused = true)
            if (player.currentMediaItem != null) queue.savePosition(player.currentPosition)
            player.release()
            release()
        }
        session = null
        scope.cancel()
        super.onDestroy()
    }

    private fun report(player: Player) {
        val active = player.playbackState == Player.STATE_READY || player.playbackState == Player.STATE_BUFFERING
        reporter.update(
            trackId = player.currentMediaItem?.trackId?.takeIf { active },
            positionMs = player.currentPosition,
            durationMs = player.duration.takeIf { it != C.TIME_UNSET } ?: player.mediaMetadata.durationMs,
            isPaused = !player.playWhenReady,
        )
    }

    /**
     * A song failed to load. When that's because the app is offline, playback goes on with the next downloaded song,
     * as if the ones in between weren't in the queue; otherwise the error stays for the user to see.
     */
    private suspend fun skipOfflineSongs(player: Player) {
        if (playability.checkOnline()) return
        val queue = queue.queue.value
        val flat = queue.flat
        val after = flat.drop(queue.currentIndex + 1)
        val before = if (queue.repeat == RepeatMode.All) flat.take(queue.currentIndex) else emptyList()
        val next = (after + before).firstOrNull { playability.isDownloaded(it.item.id) } ?: return
        this.queue.moveTo(next.uid)
        player.prepare()
        player.play()
    }

    /** Makes the player's song list match [queue], without interrupting the current song when it stays current. */
    private fun apply(player: Player, queue: PlayQueue<TrackEntity>) {
        val repeatMode = queue.repeat.toPlayer()
        if (player.repeatMode != repeatMode) player.repeatMode = repeatMode

        val flat = queue.flat
        if (flat.isEmpty()) {
            if (player.mediaItemCount > 0) {
                player.stop()
                player.clearMediaItems()
            }
            return
        }
        val index = queue.currentIndex
        val uids = flat.map { it.uid.toString() }
        val playerUids = List(player.mediaItemCount) { player.getMediaItemAt(it).mediaId }
        val playing = player.currentMediaItemIndex

        when {
            uids == playerUids -> if (playing != index) player.seekTo(index, 0)
            playerUids.getOrNull(playing) == uids[index] -> {
                if (playerUids.subList(playing + 1, playerUids.size) != uids.subList(index + 1, uids.size)) {
                    player.replaceMediaItems(playing + 1, playerUids.size, flat.subList(index + 1, flat.size).map(::mediaItem))
                }
                if (playerUids.subList(0, playing) != uids.subList(0, index)) {
                    player.replaceMediaItems(0, playing, flat.subList(0, index).map(::mediaItem))
                }
            }
            else -> {
                // Only the first load resumes where the song was left.
                val startPositionMs = if (playerUids.isEmpty()) this.queue.positionMs else 0
                player.setMediaItems(flat.map(::mediaItem), index, startPositionMs)
            }
        }
    }

    private fun mediaItem(entry: QueueEntry<TrackEntity>): MediaItem {
        val track = entry.item
        return MediaItem.Builder()
            .setMediaId(entry.uid.toString())
            .setUri(streamUrls.original(track.id))
            .setCustomCacheKey(track.id)
            .setMediaMetadata(
                MediaMetadata.Builder()
                    .setTitle(track.name)
                    .setArtist(track.artistNames)
                    .setAlbumTitle(track.albumName)
                    .setDurationMs(track.durationMs)
                    .setArtworkUri(artwork.url(track.imageItemId, track.imageTag, ARTWORK_PX)?.let(Uri::parse))
                    .setIsPlayable(true)
                    .setIsBrowsable(false)
                    .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
                    .setExtras(Bundle().apply { putString(EXTRA_TRACK_ID, track.id) })
                    .build(),
            )
            .build()
    }

    /**
     * Plays a song's downloaded file when there is one; otherwise streams it with the access token in a header,
     * through the on-disk streaming cache. Checked as each song opens, so a song downloaded mid-queue plays offline.
     */
    private fun dataSourceFactory(): DataSource.Factory {
        val http = DefaultHttpDataSource.Factory()
            .setUserAgent("Lira/${BuildConfig.VERSION_NAME}")
            .setAllowCrossProtocolRedirects(true)
        val cached = CacheDataSource.Factory()
            .setCache(cache)
            .setUpstreamDataSourceFactory(http)
            .setFlags(CacheDataSource.FLAG_IGNORE_CACHE_ON_ERROR)
        // Resolved on the player's loading thread, so the database lookup doesn't block the main thread.
        return ResolvingDataSource.Factory(DefaultDataSource.Factory(this, cached)) { spec ->
            val local = spec.key?.let { trackId -> runBlocking { downloads.localFile(trackId) } }?.takeIf { it.exists() }
            when {
                local != null -> spec.buildUpon().setUri(Uri.fromFile(local)).setKey(null).build()
                else -> streamUrls.authorization()?.let { spec.withAdditionalHeaders(mapOf("Authorization" to it)) } ?: spec
            }
        }
    }

    private inner class SessionCallback : MediaSession.Callback {
        /** A play command with nothing loaded, such as a headset button after the app was closed, resumes the saved queue. */
        override fun onPlaybackResumption(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            isForPlayback: Boolean,
        ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> {
            val result = SettableFuture.create<MediaSession.MediaItemsWithStartPosition>()
            scope.launch {
                queue.awaitRestored()
                val saved = queue.queue.value
                result.set(
                    MediaSession.MediaItemsWithStartPosition(
                        saved.flat.map(::mediaItem),
                        saved.currentIndex.coerceAtLeast(0),
                        queue.positionMs,
                    ),
                )
            }
            return result
        }
    }

    private companion object {
        val PROGRESS_TICK = 5.seconds
        const val ARTWORK_PX = 512
        const val EXTRA_TRACK_ID = "lira.trackId"

        /** Loading errors: no connection, timeouts, HTTP errors, unreadable files. */
        val IO_ERRORS = 2000..2999

        val MediaItem.trackId: String? get() = mediaMetadata.extras?.getString(EXTRA_TRACK_ID)

        fun RepeatMode.toPlayer(): Int = when (this) {
            RepeatMode.Off -> Player.REPEAT_MODE_OFF
            RepeatMode.All -> Player.REPEAT_MODE_ALL
            RepeatMode.One -> Player.REPEAT_MODE_ONE
        }

        fun Int.toRepeatMode(): RepeatMode = when (this) {
            Player.REPEAT_MODE_ALL -> RepeatMode.All
            Player.REPEAT_MODE_ONE -> RepeatMode.One
            else -> RepeatMode.Off
        }
    }
}
