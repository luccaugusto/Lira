package dev.lira.ui.home

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.auth.SessionManager
import dev.lira.data.db.AlbumEntity
import dev.lira.data.db.LibraryCounts
import dev.lira.data.db.PlaylistRow
import dev.lira.library.LibraryRepository
import dev.lira.sync.SyncRunner
import dev.lira.sync.SyncStatus
import dev.lira.sync.account
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.stateIn

class HomeViewModel(
    sessionManager: SessionManager,
    library: LibraryRepository,
    private val syncRunner: SyncRunner,
) : ViewModel() {
    private val account = checkNotNull(sessionManager.session).account

    val syncStatus: StateFlow<SyncStatus> = syncRunner.status
    val counts: StateFlow<LibraryCounts?> = library.counts(account).state(null)
    val recentAlbums: StateFlow<List<AlbumEntity>> = library.recentAlbums(account, ROW_SIZE).state(emptyList())
    val playlists: StateFlow<List<PlaylistRow>> = library.playlistsPreview(account, ROW_SIZE).state(emptyList())
    val favoriteAlbums: StateFlow<List<AlbumEntity>> = library.favoriteAlbums(account, ROW_SIZE).state(emptyList())

    fun refresh() = syncRunner.request(account)

    private fun <T> Flow<T>.state(initial: T) = stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), initial)

    private companion object {
        const val ROW_SIZE = 20
    }
}
