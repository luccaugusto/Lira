package dev.lira.ui.library

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.paging.cachedIn
import dev.lira.auth.SessionManager
import dev.lira.library.LibraryRepository
import dev.lira.sync.SyncRunner
import dev.lira.sync.SyncStatus
import dev.lira.sync.account
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

enum class LibraryTab(val title: String) { Playlists("Playlists"), Albums("Albums"), Artists("Artists"), Songs("Songs"), Favourites("Favourites") }

class LibraryViewModel(
    sessionManager: SessionManager,
    library: LibraryRepository,
    private val syncRunner: SyncRunner,
) : ViewModel() {
    private val account = checkNotNull(sessionManager.session).account

    private val _tab = MutableStateFlow(LibraryTab.Playlists)
    val tab: StateFlow<LibraryTab> = _tab.asStateFlow()

    val syncStatus: StateFlow<SyncStatus> = syncRunner.status

    val playlists = library.playlists(account).cachedIn(viewModelScope)
    val albums = library.albums(account).cachedIn(viewModelScope)
    val artists = library.artists(account).cachedIn(viewModelScope)
    val songs = library.tracks(account).cachedIn(viewModelScope)
    val favouriteSongs = library.tracks(account, favoritesOnly = true).cachedIn(viewModelScope)

    fun selectTab(tab: LibraryTab) {
        _tab.value = tab
    }

    fun refresh() = syncRunner.request(account)
}
