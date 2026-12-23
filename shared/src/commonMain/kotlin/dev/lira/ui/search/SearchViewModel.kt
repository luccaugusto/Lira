package dev.lira.ui.search

import androidx.lifecycle.ViewModel
import dev.lira.auth.SessionManager
import dev.lira.auth.account
import dev.lira.data.db.TrackEntity
import dev.lira.library.LibraryRepository
import dev.lira.library.SearchResults
import dev.lira.playback.Playability
import dev.lira.playback.PlaybackController
import dev.lira.playback.TrackStatus
import dev.lira.ui.stateIn
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.mapLatest

@OptIn(FlowPreview::class, ExperimentalCoroutinesApi::class)
class SearchViewModel(
    sessionManager: SessionManager,
    library: LibraryRepository,
    private val playback: PlaybackController,
    playability: Playability,
) : ViewModel() {
    private val account = checkNotNull(sessionManager.session).account
    val trackStatus: StateFlow<TrackStatus> = playability.trackStatus

    private val _query = MutableStateFlow("")
    val query: StateFlow<String> = _query.asStateFlow()

    val results: StateFlow<SearchResults> = _query
        .debounce(150)
        .mapLatest { library.search(account, it) }
        .stateIn(this, SearchResults())

    fun onQueryChange(value: String) {
        _query.value = value
    }

    fun play(track: TrackEntity) = playback.play(listOf(track), 0, "Search")

    fun addToQueue(track: TrackEntity) = playback.addToQueue(listOf(track))
}
