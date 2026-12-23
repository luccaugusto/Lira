package dev.lira.playback

import dev.lira.connectivity.Connectivity
import dev.lira.data.db.DownloadState
import dev.lira.data.db.TrackEntity
import dev.lira.downloads.Downloads
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn

/** What a song row shows: whether the song can play right now, and its download state. */
data class TrackStatus(
    private val offlinePlayable: Set<String>? = null,
    private val downloads: Map<String, DownloadState> = emptyMap(),
) {
    fun playable(trackId: String): Boolean = offlinePlayable?.contains(trackId) ?: true
    fun state(trackId: String): DownloadState? = downloads[trackId]
}

/** Which songs can be played right now: downloaded ones always, the others only while online. */
class Playability(private val downloads: Downloads, private val connectivity: Connectivity) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    /** Null while online, when every song can play; otherwise the ids of the downloaded songs. */
    val offlinePlayable: StateFlow<Set<String>?> = combine(connectivity.online, downloads.states) { online, states ->
        if (online) null else states.filterValues { it == DownloadState.Done }.keys
    }.stateIn(scope, SharingStarted.Eagerly, null)

    val trackStatus: StateFlow<TrackStatus> = combine(offlinePlayable, downloads.states, ::TrackStatus)
        .stateIn(scope, SharingStarted.Eagerly, TrackStatus())

    fun isPlayable(trackId: String): Boolean = offlinePlayable.value?.contains(trackId) ?: true

    /** The songs of [tracks] that can play, with [startIndex] moved to match; null when the chosen song can't. */
    fun playableOnly(tracks: List<TrackEntity>, startIndex: Int?): Pair<List<TrackEntity>, Int?>? =
        playableSlice(tracks, startIndex) { isPlayable(it.id) }

    fun isDownloaded(trackId: String): Boolean = downloads.states.value[trackId] == DownloadState.Done

    /** Checks the server now and returns whether the app is online. */
    suspend fun checkOnline(): Boolean = connectivity.checkNow()
}

/** [items] without the ones [playable] rejects, and the position of [startIndex]'s item among the rest. */
fun <T> playableSlice(items: List<T>, startIndex: Int?, playable: (T) -> Boolean): Pair<List<T>, Int?>? {
    if (startIndex != null && items.getOrNull(startIndex)?.let(playable) != true) return null
    val kept = ArrayList<T>(items.size)
    var newIndex: Int? = null
    items.forEachIndexed { index, item ->
        if (playable(item)) {
            if (index == startIndex) newIndex = kept.size
            kept += item
        }
    }
    return if (kept.isEmpty()) null else kept to newIndex
}
