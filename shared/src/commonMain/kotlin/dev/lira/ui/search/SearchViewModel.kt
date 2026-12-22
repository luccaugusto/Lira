package dev.lira.ui.search

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.auth.SessionManager
import dev.lira.data.db.TrackEntity
import dev.lira.library.LibraryRepository
import dev.lira.library.SearchResults
import dev.lira.playback.PlaybackController
import dev.lira.sync.account
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.mapLatest
import kotlinx.coroutines.flow.stateIn

@OptIn(FlowPreview::class, ExperimentalCoroutinesApi::class)
class SearchViewModel(
    sessionManager: SessionManager,
    library: LibraryRepository,
    private val playback: PlaybackController,
) : ViewModel() {
    private val account = checkNotNull(sessionManager.session).account

    private val _query = MutableStateFlow("")
    val query: StateFlow<String> = _query.asStateFlow()

    val results: StateFlow<SearchResults> = _query
        .debounce(150)
        .mapLatest { library.search(account, it) }
        .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), SearchResults())

    fun onQueryChange(value: String) {
        _query.value = value
    }

    fun play(track: TrackEntity) = playback.play(listOf(track), 0, "Search")

    fun addToQueue(track: TrackEntity) = playback.addToQueue(listOf(track))
}
