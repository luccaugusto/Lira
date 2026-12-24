package dev.lira.ui.detail

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.paging.cachedIn
import dev.lira.auth.SessionManager
import dev.lira.auth.account
import dev.lira.data.db.AlbumEntity
import dev.lira.data.db.ArtistEntity
import dev.lira.data.db.CollectionKind
import dev.lira.data.db.PlaylistRow
import dev.lira.data.db.TrackEntity
import dev.lira.downloads.CollectionStatus
import dev.lira.downloads.Downloads
import dev.lira.library.LibraryRepository
import dev.lira.playback.Playability
import dev.lira.playback.PlaybackController
import dev.lira.playback.TrackStatus
import dev.lira.ui.stateIn
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

/** A downloadable album or playlist page. */
abstract class CollectionViewModel(
    private val kind: CollectionKind,
    private val id: String,
    sessionManager: SessionManager,
    protected val playback: PlaybackController,
    private val downloads: Downloads,
    playability: Playability,
) : ViewModel() {
    protected val account = checkNotNull(sessionManager.session).account
    val trackStatus: StateFlow<TrackStatus> = playability.trackStatus
    val download: StateFlow<CollectionStatus?> = downloads.status(account, kind, id).stateIn(this, null)

    fun addToQueue(track: TrackEntity) = playback.addToQueue(listOf(track))

    fun download(on: Boolean) {
        viewModelScope.launch { downloads.setDownloaded(account, kind, id, on) }
    }
}

class AlbumViewModel(
    id: String,
    sessionManager: SessionManager,
    library: LibraryRepository,
    playback: PlaybackController,
    downloads: Downloads,
    playability: Playability,
) : CollectionViewModel(CollectionKind.Album, id, sessionManager, playback, downloads, playability) {
    val album: StateFlow<AlbumEntity?> = library.album(account, id).stateIn(this, null)
    val artists: StateFlow<List<ArtistEntity>> = library.albumArtists(account, id).stateIn(this, emptyList())
    val tracks: StateFlow<List<TrackEntity>> = library.albumTracks(account, id).stateIn(this, emptyList())

    /** Plays the song at [index], or from the start when it is null. */
    fun play(index: Int?) = playback.play(tracks.value, index, album.value?.name ?: "Album")

    fun shuffle() = playback.shuffle(tracks.value, album.value?.name ?: "Album")
}

class ArtistViewModel(
    private val id: String,
    sessionManager: SessionManager,
    private val library: LibraryRepository,
    private val playback: PlaybackController,
) : ViewModel() {
    private val account = checkNotNull(sessionManager.session).account
    val artist: StateFlow<ArtistEntity?> = library.artist(account, id).stateIn(this, null)
    val albums: StateFlow<List<AlbumEntity>> = library.artistAlbums(account, id).stateIn(this, emptyList())

    /** Plays every album of the artist, newest first. */
    fun play() {
        viewModelScope.launch { playback.play(library.artistTracks(account, id), null, sourceName()) }
    }

    fun shuffle() {
        viewModelScope.launch { playback.shuffle(library.artistTracks(account, id), sourceName()) }
    }

    private fun sourceName() = artist.value?.name ?: "Artist"
}

class PlaylistViewModel(
    private val id: String,
    sessionManager: SessionManager,
    private val library: LibraryRepository,
    playback: PlaybackController,
    downloads: Downloads,
    playability: Playability,
) : CollectionViewModel(CollectionKind.Playlist, id, sessionManager, playback, downloads, playability) {
    val playlist: StateFlow<PlaylistRow?> = library.playlist(account, id).stateIn(this, null)
    val tracks = library.playlistTracks(account, id).cachedIn(viewModelScope)

    /** Plays the song at [index], or from the start when it is null. */
    fun play(index: Int?) {
        viewModelScope.launch { playback.play(library.playlistTrackList(account, id), index, playlist.value?.name ?: "Playlist") }
    }

    fun shuffle() {
        viewModelScope.launch { playback.shuffle(library.playlistTrackList(account, id), playlist.value?.name ?: "Playlist") }
    }
}
