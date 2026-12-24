package dev.lira.library

import androidx.paging.Pager
import androidx.paging.PagingConfig
import androidx.paging.PagingData
import androidx.paging.PagingSource
import dev.lira.auth.Account
import dev.lira.data.db.AlbumEntity
import dev.lira.data.db.ArtistEntity
import dev.lira.data.db.LibraryDao
import dev.lira.data.db.PlaylistRow
import dev.lira.data.db.PlaylistTrackRow
import dev.lira.data.db.TrackEntity
import kotlinx.coroutines.flow.Flow

data class SearchResults(
    val artists: List<ArtistEntity> = emptyList(),
    val albums: List<AlbumEntity> = emptyList(),
    val tracks: List<TrackEntity> = emptyList(),
) {
    val isEmpty: Boolean get() = artists.isEmpty() && albums.isEmpty() && tracks.isEmpty()
}

/** The signed-in account's library as stored on the device. Screens read only from here, never from the server. */
class LibraryRepository(private val dao: LibraryDao) {

    fun counts(account: Account) = dao.counts(account.serverId, account.userId)

    // With downloadedOnly, only what has a downloaded song: albums, artists and playlists with at least one.

    fun artists(account: Account, favoritesOnly: Boolean = false, downloadedOnly: Boolean = false): Flow<PagingData<ArtistEntity>> =
        pager { dao.artistsPaged(account.serverId, account.userId, favoritesOnly, downloadedOnly) }

    fun albums(account: Account, favoritesOnly: Boolean = false, downloadedOnly: Boolean = false): Flow<PagingData<AlbumEntity>> =
        pager { dao.albumsPaged(account.serverId, account.userId, favoritesOnly, downloadedOnly) }

    fun tracks(account: Account, favoritesOnly: Boolean = false, downloadedOnly: Boolean = false): Flow<PagingData<TrackEntity>> =
        pager { dao.tracksPaged(account.serverId, account.userId, favoritesOnly, downloadedOnly) }

    /** Up to [limit] songs of [tracks], starting at [offset]. */
    suspend fun tracks(account: Account, favoritesOnly: Boolean, downloadedOnly: Boolean, offset: Int, limit: Int): List<TrackEntity> =
        dao.tracks(account.serverId, account.userId, favoritesOnly, downloadedOnly, offset, limit)

    fun playlists(account: Account, downloadedOnly: Boolean = false): Flow<PagingData<PlaylistRow>> =
        pager { dao.playlistsPaged(account.serverId, account.userId, downloadedOnly) }

    fun recentAlbums(account: Account, limit: Int) = dao.recentAlbums(account.serverId, account.userId, limit)
    fun favoriteAlbums(account: Account, limit: Int) = dao.favoriteAlbums(account.serverId, account.userId, limit)
    fun playlistsPreview(account: Account, limit: Int) = dao.playlists(account.serverId, account.userId, limit)

    fun album(account: Account, id: String) = dao.album(account.serverId, account.userId, id)
    fun albumTracks(account: Account, id: String) = dao.albumTracks(account.serverId, account.userId, id)
    fun albumArtists(account: Account, id: String) = dao.albumArtists(account.serverId, account.userId, id)

    fun artist(account: Account, id: String) = dao.artist(account.serverId, account.userId, id)
    fun artistAlbums(account: Account, id: String) = dao.artistAlbums(account.serverId, account.userId, id)
    suspend fun artistTracks(account: Account, id: String) = dao.artistTracks(account.serverId, account.userId, id)

    fun playlist(account: Account, id: String) = dao.playlist(account.serverId, account.userId, id)
    fun playlistTracks(account: Account, id: String): Flow<PagingData<PlaylistTrackRow>> =
        pager { dao.playlistTracksPaged(account.serverId, account.userId, id) }

    /** The same songs as [playlistTracks], all at once. */
    suspend fun playlistTrackList(account: Account, id: String): List<TrackEntity> =
        dao.playlistTracks(account.serverId, account.userId, id)

    suspend fun search(account: Account, input: String): SearchResults {
        val match = ftsMatchQuery(input) ?: return SearchResults()
        return SearchResults(
            artists = dao.searchArtists(account.serverId, account.userId, match, SEARCH_ARTISTS),
            albums = dao.searchAlbums(account.serverId, account.userId, match, SEARCH_ALBUMS),
            tracks = dao.searchTracks(account.serverId, account.userId, match, SEARCH_TRACKS),
        )
    }

    private fun <T : Any> pager(source: () -> PagingSource<Int, T>): Flow<PagingData<T>> =
        Pager(PagingConfig(pageSize = PAGE_SIZE, enablePlaceholders = true), pagingSourceFactory = source).flow

    private companion object {
        const val PAGE_SIZE = 60
        const val SEARCH_ARTISTS = 5
        const val SEARCH_ALBUMS = 10
        const val SEARCH_TRACKS = 50
    }
}
