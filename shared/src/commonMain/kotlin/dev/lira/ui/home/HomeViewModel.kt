package dev.lira.ui.home

import androidx.lifecycle.ViewModel
import dev.lira.auth.SessionManager
import dev.lira.auth.account
import dev.lira.data.db.AlbumEntity
import dev.lira.data.db.LibraryCounts
import dev.lira.data.db.PlaylistRow
import dev.lira.library.LibraryRepository
import dev.lira.sync.SyncRunner
import dev.lira.sync.SyncStatus
import dev.lira.ui.stateIn
import kotlinx.coroutines.flow.StateFlow

class HomeViewModel(
    sessionManager: SessionManager,
    library: LibraryRepository,
    private val syncRunner: SyncRunner,
) : ViewModel() {
    private val account = checkNotNull(sessionManager.session).account

    val syncStatus: StateFlow<SyncStatus> = syncRunner.status
    val counts: StateFlow<LibraryCounts?> = library.counts(account).stateIn(this, null)
    val recentAlbums: StateFlow<List<AlbumEntity>> = library.recentAlbums(account, ROW_SIZE).stateIn(this, emptyList())
    val playlists: StateFlow<List<PlaylistRow>> = library.playlistsPreview(account, ROW_SIZE).stateIn(this, emptyList())
    val favoriteAlbums: StateFlow<List<AlbumEntity>> = library.favoriteAlbums(account, ROW_SIZE).stateIn(this, emptyList())

    fun refresh() = syncRunner.request(account)

    private companion object {
        const val ROW_SIZE = 20
    }
}
