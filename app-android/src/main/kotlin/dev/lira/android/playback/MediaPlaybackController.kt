package dev.lira.android.playback

import android.content.ComponentName
import android.content.Context
import android.net.Uri
import android.os.Bundle
import androidx.core.content.ContextCompat
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.Util
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import dev.lira.data.db.TrackEntity
import dev.lira.data.jellyfin.Artwork
import dev.lira.playback.NowPlaying
import dev.lira.playback.PlaybackController
import dev.lira.playback.PlaybackState
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import java.util.concurrent.ExecutionException
import kotlin.time.Duration.Companion.milliseconds

/** Drives [PlaybackService] through a media controller. Connects on the first command, and again if the service went away; call from the main thread. */
class MediaPlaybackController(private val context: Context, private val artwork: Artwork) : PlaybackController {
    private val _state = MutableStateFlow(PlaybackState())
    override val state: StateFlow<PlaybackState> = _state.asStateFlow()

    private val scope = MainScope()
    private var controller: MediaController? = null
    private var connecting: ListenableFuture<MediaController>? = null
    private val pending = mutableListOf<(MediaController) -> Unit>()
    private var positionTicker: Job? = null

    override fun play(tracks: List<TrackEntity>, startIndex: Int) {
        if (tracks.isEmpty()) return
        val items = tracks.map(::mediaItem)
        withController {
            it.setMediaItems(items, startIndex.coerceIn(items.indices), 0)
            it.prepare()
            it.play()
        }
    }

    override fun togglePlayPause() = withController { Util.handlePlayPauseButtonAction(it) }

    override fun next() = withController { it.seekToNext() }

    override fun previous() = withController { it.seekToPrevious() }

    override fun seekTo(positionMs: Long) = withController { it.seekTo(positionMs) }

    private fun withController(command: (MediaController) -> Unit) {
        controller?.let { return command(it) }
        pending += command
        if (connecting != null) return

        val token = SessionToken(context, ComponentName(context, PlaybackService::class.java))
        val future = MediaController.Builder(context, token)
            .setListener(object : MediaController.Listener {
                override fun onDisconnected(controller: MediaController) {
                    positionTicker?.cancel()
                    this@MediaPlaybackController.controller = null
                    _state.value = PlaybackState()
                }
            })
            .buildAsync()
        connecting = future
        future.addListener({
            connecting = null
            val connected = try {
                future.get()
            } catch (_: ExecutionException) {
                pending.clear()
                return@addListener
            }
            controller = connected
            connected.addListener(object : Player.Listener {
                override fun onEvents(player: Player, events: Player.Events) = update(player)

                override fun onIsPlayingChanged(isPlaying: Boolean) {
                    positionTicker?.cancel()
                    positionTicker = if (isPlaying) {
                        scope.launch {
                            while (true) {
                                delay(POSITION_TICK)
                                update(connected)
                            }
                        }
                    } else {
                        null
                    }
                }
            })
            pending.forEach { it(connected) }
            pending.clear()
            update(connected)
        }, ContextCompat.getMainExecutor(context))
    }

    private fun update(player: Player) {
        val item = player.currentMediaItem
        val metadata = item?.mediaMetadata
        val duration = player.duration.takeIf { it != C.TIME_UNSET } ?: metadata?.durationMs ?: 0
        _state.value = PlaybackState(
            current = item?.let { nowPlaying(it.mediaId, it.mediaMetadata) },
            isPlaying = !Util.shouldShowPlayButton(player),
            isBuffering = player.playbackState == Player.STATE_BUFFERING,
            positionMs = player.currentPosition,
            durationMs = duration,
            hasNext = player.hasNextMediaItem(),
            error = player.playerError?.let(::describe),
        )
    }

    private fun mediaItem(track: TrackEntity): MediaItem = MediaItem.Builder()
        .setMediaId(track.id)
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
                .setExtras(
                    Bundle().apply {
                        putString(EXTRA_ALBUM_ID, track.albumId)
                        putString(EXTRA_IMAGE_ITEM_ID, track.imageItemId)
                        putString(EXTRA_IMAGE_TAG, track.imageTag)
                    },
                )
                .build(),
        )
        .build()

    private fun nowPlaying(trackId: String, metadata: MediaMetadata) = NowPlaying(
        trackId = trackId,
        title = metadata.title?.toString().orEmpty(),
        artist = metadata.artist?.toString().orEmpty(),
        album = metadata.albumTitle?.toString(),
        albumId = metadata.extras?.getString(EXTRA_ALBUM_ID),
        imageItemId = metadata.extras?.getString(EXTRA_IMAGE_ITEM_ID),
        imageTag = metadata.extras?.getString(EXTRA_IMAGE_TAG),
    )

    private fun describe(error: PlaybackException): String = when (error.errorCode) {
        PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED,
        PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT,
        -> "Can't reach the server."
        PlaybackException.ERROR_CODE_IO_BAD_HTTP_STATUS -> "The server refused to send this song."
        PlaybackException.ERROR_CODE_PARSING_CONTAINER_UNSUPPORTED,
        PlaybackException.ERROR_CODE_DECODING_FORMAT_UNSUPPORTED,
        PlaybackException.ERROR_CODE_DECODER_INIT_FAILED,
        -> "This phone can't play this song's file format."
        else -> "Can't play this song."
    }

    private companion object {
        const val ARTWORK_PX = 512
        const val EXTRA_ALBUM_ID = "lira.albumId"
        const val EXTRA_IMAGE_ITEM_ID = "lira.imageItemId"
        const val EXTRA_IMAGE_TAG = "lira.imageTag"
        val POSITION_TICK = 500.milliseconds
    }
}
