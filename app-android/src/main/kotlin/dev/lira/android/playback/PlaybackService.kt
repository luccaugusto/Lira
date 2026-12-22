package dev.lira.android.playback

import android.app.PendingIntent
import android.content.Intent
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.datasource.ResolvingDataSource
import androidx.media3.datasource.cache.CacheDataSource
import androidx.media3.datasource.cache.SimpleCache
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import dev.lira.BuildConfig
import dev.lira.android.MainActivity
import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import dev.lira.data.jellyfin.StreamUrls
import dev.lira.playback.PlayReporter
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.koin.core.component.KoinComponent
import org.koin.core.component.inject
import kotlin.time.Duration.Companion.seconds

/**
 * Plays music in a foreground service, so it keeps going with the app closed. The media session gives the
 * notification, lock-screen and headset controls; audio focus pauses for calls and unplugged headphones pause it.
 */
class PlaybackService : MediaSessionService(), KoinComponent {
    private val streamUrls: StreamUrls by inject()
    private val cache: SimpleCache by inject()
    private val reporter: PlayReporter by inject()
    private val sessionManager: SessionManager by inject()

    private val scope = MainScope()
    private var session: MediaSession? = null
    private var progressTicker: Job? = null

    override fun onCreate() {
        super.onCreate()
        val player = ExoPlayer.Builder(this)
            .setMediaSourceFactory(DefaultMediaSourceFactory(dataSourceFactory()))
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

            override fun onIsPlayingChanged(isPlaying: Boolean) {
                progressTicker?.cancel()
                progressTicker = if (isPlaying) {
                    scope.launch {
                        while (true) {
                            delay(PROGRESS_TICK)
                            report(player)
                        }
                    }
                } else {
                    null
                }
            }
        })
        scope.launch {
            sessionManager.state.collect {
                if (it == AuthState.SignedOut) {
                    player.stop()
                    player.clearMediaItems()
                }
            }
        }
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        if (!isPlaybackOngoing) pauseAllPlayersAndStopSelf()
    }

    override fun onDestroy() {
        session?.run {
            reporter.update(trackId = null, positionMs = player.currentPosition, isPaused = true)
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
            trackId = player.currentMediaItem?.mediaId?.takeIf { active },
            positionMs = player.currentPosition,
            isPaused = !player.playWhenReady,
        )
    }

    /** Streams with the access token in a header, through the on-disk streaming cache. */
    private fun dataSourceFactory(): DataSource.Factory {
        val http = DefaultHttpDataSource.Factory()
            .setUserAgent("Lira/${BuildConfig.VERSION_NAME}")
            .setAllowCrossProtocolRedirects(true)
        val authorized = ResolvingDataSource.Factory(http) { spec ->
            streamUrls.authorization()?.let { spec.withAdditionalHeaders(mapOf("Authorization" to it)) } ?: spec
        }
        return CacheDataSource.Factory()
            .setCache(cache)
            .setUpstreamDataSourceFactory(authorized)
            .setFlags(CacheDataSource.FLAG_IGNORE_CACHE_ON_ERROR)
    }

    /** Controllers send songs by id only; the stream address is filled in here, where the player runs. */
    private inner class SessionCallback : MediaSession.Callback {
        override fun onAddMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: List<MediaItem>,
        ): ListenableFuture<List<MediaItem>> = Futures.immediateFuture(
            mediaItems.map { item ->
                item.buildUpon()
                    .setUri(streamUrls.original(item.mediaId))
                    .setCustomCacheKey(item.mediaId)
                    .build()
            },
        )
    }

    private companion object {
        val PROGRESS_TICK = 5.seconds
    }
}
