package dev.lira.android.playback

import android.content.ComponentName
import android.content.Context
import androidx.core.content.ContextCompat
import androidx.media3.common.C
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.Util
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import dev.lira.data.db.TrackEntity
import dev.lira.playback.NowPlaying
import dev.lira.playback.PlaybackController
import dev.lira.playback.PlaybackState
import dev.lira.playback.Playability
import dev.lira.playback.QueueManager
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import java.util.concurrent.ExecutionException
import kotlin.time.Duration.Companion.milliseconds

/**
 * Drives [PlaybackService] through a media controller. Connects on the first command, and again if the service went
 * away; call from the main thread. What is loaded comes from the queue, so a restored queue shows before the
 * service runs.
 */
class MediaPlaybackController(
    private val context: Context,
    private val queue: QueueManager,
    private val playability: Playability,
) : PlaybackController {
    /** What the connected player reports; null while not connected. */
    private data class PlayerSnapshot(
        val uid: Long?,
        val isPlaying: Boolean,
        val isBuffering: Boolean,
        val positionMs: Long,
        val durationMs: Long,
        val error: String?,
    )

    private val scope = MainScope()
    private val snapshot = MutableStateFlow<PlayerSnapshot?>(null)

    override val state: StateFlow<PlaybackState> = combine(queue.queue, snapshot) { queue, player ->
        val current = queue.current ?: return@combine PlaybackState(shuffle = queue.shuffle, repeat = queue.repeat)
        val live = player?.takeIf { it.uid == current.uid }
        PlaybackState(
            current = nowPlaying(current.item),
            isPlaying = live?.isPlaying ?: false,
            isBuffering = live?.isBuffering ?: false,
            positionMs = live?.positionMs ?: this.queue.positionMs,
            durationMs = live?.durationMs?.takeIf { it > 0 } ?: current.item.durationMs ?: 0,
            hasNext = queue.hasNext,
            shuffle = queue.shuffle,
            repeat = queue.repeat,
            error = live?.error,
        )
    }.stateIn(scope, SharingStarted.Eagerly, PlaybackState())

    private var controller: MediaController? = null
    private var connecting: ListenableFuture<MediaController>? = null
    private val pending = mutableListOf<(MediaController) -> Unit>()
    private var positionTicker: Job? = null

    override fun play(tracks: List<TrackEntity>, startIndex: Int?, sourceName: String) {
        val (playable, start) = playability.playableOnly(tracks, startIndex) ?: return
        queue.start(playable, start, sourceName)
        startPlaying()
    }

    override fun addToQueue(tracks: List<TrackEntity>) {
        val playable = tracks.filter { playability.isPlayable(it.id) }
        if (playable.isNotEmpty()) queue.add(playable)
    }

    override fun skipTo(uid: Long) {
        queue.moveTo(uid)
        startPlaying()
    }

    override fun togglePlayPause() = withController { Util.handlePlayPauseButtonAction(it) }

    override fun next() = withController { it.seekToNext() }

    override fun previous() = withController { it.seekToPrevious() }

    override fun seekTo(positionMs: Long) = withController { it.seekTo(positionMs) }

    override fun toggleShuffle() = queue.setShuffle(!queue.queue.value.shuffle)

    override fun cycleRepeat() = queue.setRepeat(queue.queue.value.repeat.next())

    /** The service loads the new queue before it handles this command, which was sent after the queue changed. */
    private fun startPlaying() = withController {
        it.prepare()
        it.play()
    }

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
                    snapshot.value = null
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
        snapshot.value = PlayerSnapshot(
            uid = player.currentMediaItem?.mediaId?.toLongOrNull(),
            isPlaying = !Util.shouldShowPlayButton(player),
            isBuffering = player.playbackState == Player.STATE_BUFFERING,
            positionMs = player.currentPosition,
            durationMs = player.duration.takeIf { it != C.TIME_UNSET } ?: 0,
            error = player.playerError?.let(::describe),
        )
    }

    private fun nowPlaying(track: TrackEntity) = NowPlaying(
        trackId = track.id,
        title = track.name,
        artist = track.artistNames,
        album = track.albumName,
        albumId = track.albumId,
        imageItemId = track.imageItemId,
        imageTag = track.imageTag,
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
        val POSITION_TICK = 500.milliseconds
    }
}
