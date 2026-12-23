package dev.lira.ui.detail

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.paging.cachedIn
import dev.lira.auth.SessionManager
import dev.lira.data.db.AlbumEntity
import dev.lira.data.db.ArtistEntity
import dev.lira.data.db.CollectionKind
import dev.lira.data.db.PlaylistRow
import dev.lira.data.db.TrackEntity
import dev.lira.downloads.CollectionStatus
import dev.lira.downloads.Downloads
import dev.lira.library.LibraryRepository
import dev.lira.playback.PlaybackController
import dev.lira.sync.account
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch

private fun <T> Flow<T>.state(viewModel: ViewModel, initial: T) =
    stateIn(viewModel.viewModelScope, SharingStarted.WhileSubscribed(5_000), initial)

class AlbumViewModel(
    private val id: String,
    sessionManager: SessionManager,
    library: LibraryRepository,
    private val playback: PlaybackController,
    private val downloads: Downloads,
) : ViewModel() {
    private val account = checkNotNull(sessionManager.session).account
    val album: StateFlow<AlbumEntity?> = library.album(account, id).state(this, null)
    val download: StateFlow<CollectionStatus?> = downloads.status(account, CollectionKind.Album, id).state(this, null)
    val artists: StateFlow<List<ArtistEntity>> = library.albumArtists(account, id).state(this, emptyList())
    val tracks: StateFlow<List<TrackEntity>> = library.albumTracks(account, id).state(this, emptyList())

    /** Plays the song at [index], or from the start when it is null. */
    fun play(index: Int?) = playback.play(tracks.value, index, album.value?.name ?: "Album")

    fun addToQueue(track: TrackEntity) = playback.addToQueue(listOf(track))

    fun download(on: Boolean) {
        viewModelScope.launch {
            if (on) downloads.add(account, CollectionKind.Album, id) else downloads.remove(account, CollectionKind.Album, id)
        }
    }
}

class ArtistViewModel(id: String, sessionManager: SessionManager, library: LibraryRepository) : ViewModel() {
    private val account = checkNotNull(sessionManager.session).account
    val artist: StateFlow<ArtistEntity?> = library.artist(account, id).state(this, null)
    val albums: StateFlow<List<AlbumEntity>> = library.artistAlbums(account, id).state(this, emptyList())
}

class PlaylistViewModel(
    private val id: String,
    sessionManager: SessionManager,
    private val library: LibraryRepository,
    private val playback: PlaybackController,
    private val downloads: Downloads,
) : ViewModel() {
    private val account = checkNotNull(sessionManager.session).account
    val playlist: StateFlow<PlaylistRow?> = library.playlist(account, id).state(this, null)
    val download: StateFlow<CollectionStatus?> = downloads.status(account, CollectionKind.Playlist, id).state(this, null)
    val tracks = library.playlistTracks(account, id).cachedIn(viewModelScope)

    /** Plays the song at [index], or from the start when it is null. */
    fun play(index: Int?) {
        viewModelScope.launch { playback.play(library.playlistTrackList(account, id), index, playlist.value?.name ?: "Playlist") }
    }

    fun addToQueue(track: TrackEntity) = playback.addToQueue(listOf(track))

    fun download(on: Boolean) {
        viewModelScope.launch {
            if (on) downloads.add(account, CollectionKind.Playlist, id) else downloads.remove(account, CollectionKind.Playlist, id)
        }
    }
}
