package dev.lira.ui.player

import androidx.lifecycle.ViewModel
import dev.lira.playback.PlaybackController
import dev.lira.playback.PlaybackState
import kotlinx.coroutines.flow.StateFlow

class PlayerViewModel(private val playback: PlaybackController) : ViewModel() {
    val state: StateFlow<PlaybackState> = playback.state

    fun togglePlayPause() = playback.togglePlayPause()
    fun next() = playback.next()
    fun previous() = playback.previous()
    fun seekTo(positionMs: Long) = playback.seekTo(positionMs)
    fun toggleShuffle() = playback.toggleShuffle()
    fun cycleRepeat() = playback.cycleRepeat()
}
