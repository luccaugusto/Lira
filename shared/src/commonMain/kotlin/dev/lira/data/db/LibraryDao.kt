package dev.lira.data.db

import androidx.paging.PagingSource
import androidx.room.Dao
import androidx.room.Embedded
import androidx.room.Insert
import androidx.room.Query
import androidx.room.Transaction
import androidx.room.Upsert
import kotlinx.coroutines.flow.Flow

data class PlaylistRow(
    val id: String,
    val name: String,
    val imageTag: String?,
    val trackCount: Int,
    val durationMs: Long?,
)

data class PlaylistTrackRow(
    val position: Int,
    @Embedded val track: TrackEntity,
)

data class LibraryCounts(val artists: Int, val albums: Int, val tracks: Int, val playlists: Int)

/** Whether artist `a` is credited on some album. */
private const val CREDITED =
    "EXISTS (SELECT 1 FROM album_artists x WHERE x.serverId = a.serverId AND x.userId = a.userId AND x.artistId = a.id)"

/** Binds :serverId, :userId, :favoritesOnly and :downloadedOnly. */
private const val TRACKS = """
    SELECT * FROM tracks t WHERE t.serverId = :serverId AND t.userId = :userId AND (:favoritesOnly = 0 OR t.isFavorite = 1)
        AND (:downloadedOnly = 0 OR EXISTS (
            SELECT 1 FROM downloads d WHERE d.serverId = t.serverId AND d.userId = t.userId AND d.trackId = t.id AND d.state = 'Done'
        ))
    ORDER BY t.name, t.id
"""

/** [PlaylistRow]s of playlists `p`; needs a WHERE and GROUP BY p.id after it. */
private const val PLAYLIST_ROWS = """
    SELECT p.id, p.name, p.imageTag, COUNT(t.id) AS trackCount, SUM(t.durationMs) AS durationMs
    FROM playlists p
    LEFT JOIN playlist_items i ON i.serverId = p.serverId AND i.userId = p.userId AND i.playlistId = p.id
    LEFT JOIN tracks t ON t.serverId = i.serverId AND t.userId = i.userId AND t.id = i.trackId
"""

/** Items `i` and tracks `t` of one playlist, in order. Binds :serverId, :userId and :playlistId. */
private const val PLAYLIST_TRACKS = """
    FROM playlist_items i
    JOIN tracks t ON t.serverId = i.serverId AND t.userId = i.userId AND t.id = i.trackId
    WHERE i.serverId = :serverId AND i.userId = :userId AND i.playlistId = :playlistId
    ORDER BY i.position
"""

/** The library of one account. Every query is scoped to a server and user. */
@Dao
interface LibraryDao {

    // Sync writes. Upsert rather than replace: a REPLACE would delete the row and skip the FTS update triggers.

    @Upsert
    suspend fun upsertArtists(artists: List<ArtistEntity>)

    @Upsert
    suspend fun upsertAlbums(albums: List<AlbumEntity>)

    @Upsert
    suspend fun upsertTracks(tracks: List<TrackEntity>)

    @Upsert
    suspend fun upsertPlaylists(playlists: List<PlaylistEntity>)

    @Insert
    suspend fun insertAlbumArtists(rows: List<AlbumArtistEntity>)

    @Insert
    suspend fun insertPlaylistItems(rows: List<PlaylistItemEntity>)

    @Query("DELETE FROM album_artists WHERE serverId = :serverId AND userId = :userId AND albumId IN (:albumIds)")
    suspend fun deleteAlbumArtists(serverId: String, userId: String, albumIds: List<String>)

    @Transaction
    suspend fun saveAlbums(serverId: String, userId: String, albums: List<AlbumEntity>, credits: List<AlbumArtistEntity>) {
        upsertAlbums(albums)
        deleteAlbumArtists(serverId, userId, albums.map { it.id })
        insertAlbumArtists(credits)
    }

    @Query("DELETE FROM playlist_items WHERE serverId = :serverId AND userId = :userId AND playlistId = :playlistId")
    suspend fun deletePlaylistItems(serverId: String, userId: String, playlistId: String)

    @Transaction
    suspend fun replacePlaylistItems(serverId: String, userId: String, playlistId: String, items: List<PlaylistItemEntity>) {
        deletePlaylistItems(serverId, userId, playlistId)
        insertPlaylistItems(items)
    }

    @Query(
        "SELECT COALESCE(MAX(position) + 1, 0) FROM playlist_items WHERE serverId = :serverId AND userId = :userId AND playlistId = :playlistId",
    )
    suspend fun nextPlaylistPosition(serverId: String, userId: String, playlistId: String): Int

    @Transaction
    suspend fun appendPlaylistItems(serverId: String, userId: String, playlistId: String, trackIds: List<String>) {
        val start = nextPlaylistPosition(serverId, userId, playlistId)
        insertPlaylistItems(trackIds.mapIndexed { i, trackId -> PlaylistItemEntity(serverId, userId, playlistId, start + i, trackId) })
    }

    @Query("SELECT id FROM artists WHERE serverId = :serverId AND userId = :userId")
    suspend fun artistIds(serverId: String, userId: String): List<String>

    @Query("SELECT id FROM albums WHERE serverId = :serverId AND userId = :userId")
    suspend fun albumIds(serverId: String, userId: String): List<String>

    @Query("SELECT id FROM tracks WHERE serverId = :serverId AND userId = :userId")
    suspend fun trackIds(serverId: String, userId: String): List<String>

    @Query("SELECT id FROM playlists WHERE serverId = :serverId AND userId = :userId")
    suspend fun playlistIds(serverId: String, userId: String): List<String>

    @Query(
        """
        SELECT DISTINCT x.artistId FROM album_artists x
        WHERE x.serverId = :serverId AND x.userId = :userId
            AND NOT EXISTS (SELECT 1 FROM artists a WHERE a.serverId = x.serverId AND a.userId = x.userId AND a.id = x.artistId)
        """,
    )
    suspend fun missingArtistIds(serverId: String, userId: String): List<String>

    @Query("DELETE FROM artists WHERE serverId = :serverId AND userId = :userId AND id IN (:ids)")
    suspend fun deleteArtists(serverId: String, userId: String, ids: List<String>)

    @Transaction
    suspend fun deleteAlbums(serverId: String, userId: String, ids: List<String>) {
        deleteAlbumRows(serverId, userId, ids)
        deleteAlbumArtists(serverId, userId, ids)
    }

    @Query("DELETE FROM albums WHERE serverId = :serverId AND userId = :userId AND id IN (:ids)")
    suspend fun deleteAlbumRows(serverId: String, userId: String, ids: List<String>)

    @Query("DELETE FROM tracks WHERE serverId = :serverId AND userId = :userId AND id IN (:ids)")
    suspend fun deleteTracks(serverId: String, userId: String, ids: List<String>)

    @Transaction
    suspend fun deletePlaylists(serverId: String, userId: String, ids: List<String>) {
        deletePlaylistRows(serverId, userId, ids)
        deleteItemsOfPlaylists(serverId, userId, ids)
    }

    @Query("DELETE FROM playlists WHERE serverId = :serverId AND userId = :userId AND id IN (:ids)")
    suspend fun deletePlaylistRows(serverId: String, userId: String, ids: List<String>)

    @Query("DELETE FROM playlist_items WHERE serverId = :serverId AND userId = :userId AND playlistId IN (:ids)")
    suspend fun deleteItemsOfPlaylists(serverId: String, userId: String, ids: List<String>)

    @Query("UPDATE artists SET isFavorite = (id IN (:ids)) WHERE serverId = :serverId AND userId = :userId")
    suspend fun setFavoriteArtists(serverId: String, userId: String, ids: List<String>)

    @Query("UPDATE albums SET isFavorite = (id IN (:ids)) WHERE serverId = :serverId AND userId = :userId")
    suspend fun setFavoriteAlbums(serverId: String, userId: String, ids: List<String>)

    @Query("UPDATE tracks SET isFavorite = (id IN (:ids)) WHERE serverId = :serverId AND userId = :userId")
    suspend fun setFavoriteTracks(serverId: String, userId: String, ids: List<String>)

    @Query("SELECT * FROM sync_state WHERE serverId = :serverId AND userId = :userId")
    suspend fun syncState(serverId: String, userId: String): SyncStateEntity?

    @Upsert
    suspend fun saveSyncState(state: SyncStateEntity)

    // Reads for the UI.

    @Query(
        """
        SELECT
            (SELECT COUNT(*) FROM artists a WHERE a.serverId = :serverId AND a.userId = :userId AND $CREDITED) AS artists,
            (SELECT COUNT(*) FROM albums WHERE serverId = :serverId AND userId = :userId) AS albums,
            (SELECT COUNT(*) FROM tracks WHERE serverId = :serverId AND userId = :userId) AS tracks,
            (SELECT COUNT(*) FROM playlists WHERE serverId = :serverId AND userId = :userId) AS playlists
        """,
    )
    fun counts(serverId: String, userId: String): Flow<LibraryCounts>

    /** Only artists credited on an album, like the Artists tab of other players. */
    @Query(
        """
        SELECT * FROM artists a WHERE a.serverId = :serverId AND a.userId = :userId
            AND $CREDITED
            AND (:favoritesOnly = 0 OR a.isFavorite = 1)
            AND (:downloadedOnly = 0 OR EXISTS (
                SELECT 1 FROM album_artists x
                JOIN tracks t ON t.serverId = x.serverId AND t.userId = x.userId AND t.albumId = x.albumId
                JOIN downloads d ON d.serverId = t.serverId AND d.userId = t.userId AND d.trackId = t.id AND d.state = 'Done'
                WHERE x.serverId = a.serverId AND x.userId = a.userId AND x.artistId = a.id
            ))
        ORDER BY a.sortName
        """,
    )
    fun artistsPaged(serverId: String, userId: String, favoritesOnly: Boolean, downloadedOnly: Boolean): PagingSource<Int, ArtistEntity>

    @Query(
        """
        SELECT * FROM albums a WHERE a.serverId = :serverId AND a.userId = :userId AND (:favoritesOnly = 0 OR a.isFavorite = 1)
            AND (:downloadedOnly = 0 OR EXISTS (
                SELECT 1 FROM tracks t
                JOIN downloads d ON d.serverId = t.serverId AND d.userId = t.userId AND d.trackId = t.id AND d.state = 'Done'
                WHERE t.serverId = a.serverId AND t.userId = a.userId AND t.albumId = a.id
            ))
        ORDER BY a.sortName
        """,
    )
    fun albumsPaged(serverId: String, userId: String, favoritesOnly: Boolean, downloadedOnly: Boolean): PagingSource<Int, AlbumEntity>

    @Query(TRACKS)
    fun tracksPaged(serverId: String, userId: String, favoritesOnly: Boolean, downloadedOnly: Boolean): PagingSource<Int, TrackEntity>

    /** A slice of [tracksPaged], in the same order. */
    @Query("$TRACKS LIMIT :limit OFFSET :offset")
    suspend fun tracks(serverId: String, userId: String, favoritesOnly: Boolean, downloadedOnly: Boolean, offset: Int, limit: Int): List<TrackEntity>

    @Query(
        """
        $PLAYLIST_ROWS
        WHERE p.serverId = :serverId AND p.userId = :userId
            AND (:downloadedOnly = 0 OR EXISTS (
                SELECT 1 FROM playlist_items pi
                JOIN downloads d ON d.serverId = pi.serverId AND d.userId = pi.userId AND d.trackId = pi.trackId AND d.state = 'Done'
                WHERE pi.serverId = p.serverId AND pi.userId = p.userId AND pi.playlistId = p.id
            ))
        GROUP BY p.id
        ORDER BY p.sortName
        """,
    )
    fun playlistsPaged(serverId: String, userId: String, downloadedOnly: Boolean): PagingSource<Int, PlaylistRow>

    @Query(
        """
        SELECT * FROM albums WHERE serverId = :serverId AND userId = :userId
        ORDER BY dateCreated IS NULL, dateCreated DESC LIMIT :limit
        """,
    )
    fun recentAlbums(serverId: String, userId: String, limit: Int): Flow<List<AlbumEntity>>

    @Query(
        """
        SELECT * FROM albums WHERE serverId = :serverId AND userId = :userId AND isFavorite = 1
        ORDER BY sortName LIMIT :limit
        """,
    )
    fun favoriteAlbums(serverId: String, userId: String, limit: Int): Flow<List<AlbumEntity>>

    @Query(
        """
        $PLAYLIST_ROWS
        WHERE p.serverId = :serverId AND p.userId = :userId
        GROUP BY p.id
        ORDER BY p.sortName LIMIT :limit
        """,
    )
    fun playlists(serverId: String, userId: String, limit: Int): Flow<List<PlaylistRow>>

    @Query("SELECT * FROM albums WHERE serverId = :serverId AND userId = :userId AND id = :id")
    fun album(serverId: String, userId: String, id: String): Flow<AlbumEntity?>

    @Query(
        """
        SELECT * FROM tracks WHERE serverId = :serverId AND userId = :userId AND albumId = :albumId
        ORDER BY discNumber IS NULL, discNumber, trackNumber IS NULL, trackNumber, name
        """,
    )
    fun albumTracks(serverId: String, userId: String, albumId: String): Flow<List<TrackEntity>>

    @Query(
        """
        SELECT a.* FROM artists a
        JOIN album_artists x ON x.serverId = a.serverId AND x.userId = a.userId AND x.artistId = a.id
        WHERE a.serverId = :serverId AND a.userId = :userId AND x.albumId = :albumId
        ORDER BY x.position
        """,
    )
    fun albumArtists(serverId: String, userId: String, albumId: String): Flow<List<ArtistEntity>>

    @Query("SELECT * FROM artists WHERE serverId = :serverId AND userId = :userId AND id = :id")
    fun artist(serverId: String, userId: String, id: String): Flow<ArtistEntity?>

    @Query(
        """
        SELECT a.* FROM albums a
        JOIN album_artists x ON x.serverId = a.serverId AND x.userId = a.userId AND x.albumId = a.id
        WHERE a.serverId = :serverId AND a.userId = :userId AND x.artistId = :artistId
        ORDER BY a.year IS NULL, a.year DESC, a.sortName
        """,
    )
    fun artistAlbums(serverId: String, userId: String, artistId: String): Flow<List<AlbumEntity>>

    /** The songs of [artistAlbums], album by album in the same order. */
    @Query(
        """
        SELECT t.* FROM tracks t
        JOIN albums a ON a.serverId = t.serverId AND a.userId = t.userId AND a.id = t.albumId
        JOIN album_artists x ON x.serverId = a.serverId AND x.userId = a.userId AND x.albumId = a.id
        WHERE t.serverId = :serverId AND t.userId = :userId AND x.artistId = :artistId
        ORDER BY a.year IS NULL, a.year DESC, a.sortName, a.id,
            t.discNumber IS NULL, t.discNumber, t.trackNumber IS NULL, t.trackNumber, t.name
        """,
    )
    suspend fun artistTracks(serverId: String, userId: String, artistId: String): List<TrackEntity>

    @Query(
        """
        $PLAYLIST_ROWS
        WHERE p.serverId = :serverId AND p.userId = :userId AND p.id = :id
        GROUP BY p.id
        """,
    )
    fun playlist(serverId: String, userId: String, id: String): Flow<PlaylistRow?>

    @Query("SELECT i.position, t.* $PLAYLIST_TRACKS")
    fun playlistTracksPaged(serverId: String, userId: String, playlistId: String): PagingSource<Int, PlaylistTrackRow>

    /** Every row of [playlistTracksPaged], in the same order. */
    @Query("SELECT t.* $PLAYLIST_TRACKS")
    suspend fun playlistTracks(serverId: String, userId: String, playlistId: String): List<TrackEntity>

    @Query("SELECT * FROM tracks WHERE serverId = :serverId AND userId = :userId AND id IN (:ids)")
    suspend fun tracksByIds(serverId: String, userId: String, ids: List<String>): List<TrackEntity>

    @Query(
        """
        SELECT a.* FROM artists a JOIN artists_fts ON a.rowid = artists_fts.rowid
        WHERE artists_fts MATCH :match AND a.serverId = :serverId AND a.userId = :userId
        ORDER BY a.sortName LIMIT :limit
        """,
    )
    suspend fun searchArtists(serverId: String, userId: String, match: String, limit: Int): List<ArtistEntity>

    @Query(
        """
        SELECT a.* FROM albums a JOIN albums_fts ON a.rowid = albums_fts.rowid
        WHERE albums_fts MATCH :match AND a.serverId = :serverId AND a.userId = :userId
        ORDER BY a.sortName LIMIT :limit
        """,
    )
    suspend fun searchAlbums(serverId: String, userId: String, match: String, limit: Int): List<AlbumEntity>

    @Query(
        """
        SELECT t.* FROM tracks t JOIN tracks_fts ON t.rowid = tracks_fts.rowid
        WHERE tracks_fts MATCH :match AND t.serverId = :serverId AND t.userId = :userId
        ORDER BY t.name LIMIT :limit
        """,
    )
    suspend fun searchTracks(serverId: String, userId: String, match: String, limit: Int): List<TrackEntity>
}
