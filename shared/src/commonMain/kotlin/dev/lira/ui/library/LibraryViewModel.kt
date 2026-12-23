package dev.lira.ui.library

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.paging.cachedIn
import dev.lira.auth.SessionManager
import dev.lira.data.db.CollectionKind
import dev.lira.data.db.TrackEntity
import dev.lira.downloads.CollectionStatus
import dev.lira.downloads.Downloads
import dev.lira.library.LibraryRepository
import dev.lira.playback.PlaybackController
import dev.lira.sync.SyncRunner
import dev.lira.sync.SyncStatus
import dev.lira.sync.account
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch

enum class LibraryTab(val title: String) { Playlists("Playlists"), Albums("Albums"), Artists("Artists"), Songs("Songs"), Favourites("Favourites") }

class LibraryViewModel(
    sessionManager: SessionManager,
    private val library: LibraryRepository,
    private val syncRunner: SyncRunner,
    private val playback: PlaybackController,
    private val downloads: Downloads,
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
    val favouritesDownload: StateFlow<CollectionStatus?> = downloads.status(account, CollectionKind.Favourites, "")
        .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), null)

    fun selectTab(tab: LibraryTab) {
        _tab.value = tab
    }

    fun refresh() = syncRunner.request(account)

    /** Plays the song at [index] of the Songs or Favourites list and a batch of the songs after it. */
    fun playSongs(index: Int, favoritesOnly: Boolean) {
        val source = if (favoritesOnly) LibraryTab.Favourites.title else LibraryTab.Songs.title
        viewModelScope.launch { playback.play(library.tracks(account, favoritesOnly, index, SONGS_TO_QUEUE), 0, source) }
    }

    fun addToQueue(track: TrackEntity) = playback.addToQueue(listOf(track))

    fun downloadFavourites(on: Boolean) {
        viewModelScope.launch {
            if (on) downloads.add(account, CollectionKind.Favourites, "") else downloads.remove(account, CollectionKind.Favourites, "")
        }
    }

    private companion object {
        const val SONGS_TO_QUEUE = 500
    }
}
