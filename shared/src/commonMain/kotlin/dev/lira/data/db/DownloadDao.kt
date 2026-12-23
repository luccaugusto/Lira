package dev.lira.data.db

import androidx.room.Dao
import androidx.room.Entity
import androidx.room.ForeignKey
import androidx.room.Index
import androidx.room.Query
import androidx.room.Transaction
import androidx.room.Upsert
import dev.lira.downloads.DownloadQuality
import kotlinx.coroutines.flow.Flow

enum class CollectionKind { Album, Playlist, Favourites }

/** An album, playlist or the Favourites the user chose to download. Its songs are worked out from the library. */
@Entity(
    tableName = "download_collections",
    primaryKeys = ["serverId", "userId", "kind", "id"],
    foreignKeys = [
        ForeignKey(
            entity = UserEntity::class,
            parentColumns = ["serverId", "id"],
            childColumns = ["serverId", "userId"],
            onDelete = ForeignKey.CASCADE,
        ),
    ],
)
data class DownloadCollectionEntity(
    val serverId: String,
    val userId: String,
    val kind: CollectionKind,
    /** The album or playlist id; empty for Favourites. */
    val id: String,
    val addedAt: Long,
)

enum class DownloadState { Queued, Downloading, Done, Failed }

/** One song that some downloaded collection includes. */
@Entity(
    tableName = "downloads",
    primaryKeys = ["serverId", "userId", "trackId"],
    foreignKeys = [
        ForeignKey(
            entity = UserEntity::class,
            parentColumns = ["serverId", "id"],
            childColumns = ["serverId", "userId"],
            onDelete = ForeignKey.CASCADE,
        ),
    ],
    indices = [Index("serverId", "userId", "state")],
)
data class DownloadEntity(
    val serverId: String,
    val userId: String,
    val trackId: String,
    val state: DownloadState,
    /** The file in the account's download folder; set once [state] is Done. */
    val fileName: String?,
    val sizeBytes: Long?,
    val quality: DownloadQuality?,
    /** Failed attempts in a row; an attempt that downloads anything starts the count again. */
    val attempts: Int,
    /** Why the last attempt failed, in words for the user. */
    val failure: String?,
)

data class TrackDownloadState(val trackId: String, val state: DownloadState)

data class QueuedDownload(val trackId: String, val name: String, val attempts: Int)

data class CollectionProgress(val total: Int, val done: Int)

/** [name] and [artistNames] are null for a song no longer in the library. */
data class FailedDownload(val trackId: String, val name: String?, val artistNames: String?, val failure: String?)

data class DownloadSummary(val queued: Int, val downloading: Int, val done: Int, val failed: Int, val doneBytes: Long)

data class DownloadCollectionRow(
    val kind: CollectionKind,
    val id: String,
    /** Null for Favourites, and for an album or playlist no longer in the library. */
    val name: String?,
    val imageTag: String?,
)

data class CoverKey(val itemId: String, val tag: String)

/**
 * The songs some downloaded collection includes: an album's songs, a playlist's current songs, or every favourite song.
 * Binds :serverId and :userId.
 */
private const val WANTED = """
    SELECT t.id FROM tracks t
    WHERE t.serverId = :serverId AND t.userId = :userId AND (
        t.albumId IN (
            SELECT c.id FROM download_collections c
            WHERE c.serverId = :serverId AND c.userId = :userId AND c.kind = 'Album'
        )
        OR t.id IN (
            SELECT i.trackId FROM playlist_items i
            JOIN download_collections c
                ON c.serverId = i.serverId AND c.userId = i.userId AND c.kind = 'Playlist' AND c.id = i.playlistId
            WHERE i.serverId = :serverId AND i.userId = :userId
        )
        OR (t.isFavorite = 1 AND EXISTS (
            SELECT 1 FROM download_collections c
            WHERE c.serverId = :serverId AND c.userId = :userId AND c.kind = 'Favourites'
        ))
    )
"""

/** [CollectionProgress] over the account's tracks `t`; callers append AND conditions. Binds :serverId and :userId. */
private const val PROGRESS = """
    SELECT COUNT(*) AS total, COALESCE(SUM(d.state = 'Done'), 0) AS done FROM tracks t
    LEFT JOIN downloads d ON d.serverId = t.serverId AND d.userId = t.userId AND d.trackId = t.id
    WHERE t.serverId = :serverId AND t.userId = :userId
"""

/** Downloads of one account. Every query is scoped to a server and user. */
@Dao
interface DownloadDao {

    @Upsert
    suspend fun addCollection(collection: DownloadCollectionEntity)

    @Query("DELETE FROM download_collections WHERE serverId = :serverId AND userId = :userId AND kind = :kind AND id = :id")
    suspend fun removeCollection(serverId: String, userId: String, kind: CollectionKind, id: String)

    @Query("DELETE FROM download_collections WHERE serverId = :serverId AND userId = :userId")
    suspend fun removeAllCollections(serverId: String, userId: String)

    @Query(
        """
        SELECT EXISTS (SELECT 1 FROM download_collections
            WHERE serverId = :serverId AND userId = :userId AND kind = :kind AND id = :id)
        """,
    )
    fun isCollectionDownloaded(serverId: String, userId: String, kind: CollectionKind, id: String): Flow<Boolean>

    @Query(
        """
        SELECT c.kind, c.id, COALESCE(a.name, p.name) AS name, COALESCE(a.imageTag, p.imageTag) AS imageTag
        FROM download_collections c
        LEFT JOIN albums a ON c.kind = 'Album' AND a.serverId = c.serverId AND a.userId = c.userId AND a.id = c.id
        LEFT JOIN playlists p ON c.kind = 'Playlist' AND p.serverId = c.serverId AND p.userId = c.userId AND p.id = c.id
        WHERE c.serverId = :serverId AND c.userId = :userId
        ORDER BY c.kind = 'Favourites' DESC, COALESCE(a.sortName, p.sortName)
        """,
    )
    fun collections(serverId: String, userId: String): Flow<List<DownloadCollectionRow>>

    /** Adds every song a downloaded collection includes and that has no download yet. */
    @Query(
        """
        INSERT OR IGNORE INTO downloads (serverId, userId, trackId, state, fileName, sizeBytes, quality, attempts, failure)
        SELECT :serverId, :userId, w.id, 'Queued', NULL, NULL, NULL, 0, NULL FROM ($WANTED) w
        """,
    )
    suspend fun enqueueWanted(serverId: String, userId: String)

    /** Downloads no downloaded collection includes anymore. */
    @Query("SELECT * FROM downloads WHERE serverId = :serverId AND userId = :userId AND trackId NOT IN ($WANTED)")
    suspend fun unwanted(serverId: String, userId: String): List<DownloadEntity>

    @Query("DELETE FROM downloads WHERE serverId = :serverId AND userId = :userId AND trackId IN (:trackIds)")
    suspend fun delete(serverId: String, userId: String, trackIds: List<String>)

    @Query("SELECT * FROM downloads WHERE serverId = :serverId AND userId = :userId")
    suspend fun all(serverId: String, userId: String): List<DownloadEntity>

    @Query("SELECT trackId, state FROM downloads WHERE serverId = :serverId AND userId = :userId")
    fun states(serverId: String, userId: String): Flow<List<TrackDownloadState>>

    @Query(
        """
        SELECT
            COALESCE(SUM(state = 'Queued'), 0) AS queued,
            COALESCE(SUM(state = 'Downloading'), 0) AS downloading,
            COALESCE(SUM(state = 'Done'), 0) AS done,
            COALESCE(SUM(state = 'Failed'), 0) AS failed,
            COALESCE(SUM(CASE WHEN state = 'Done' THEN sizeBytes END), 0) AS doneBytes
        FROM downloads WHERE serverId = :serverId AND userId = :userId
        """,
    )
    fun summary(serverId: String, userId: String): Flow<DownloadSummary>

    @Query(
        """
        SELECT d.trackId, t.name, t.artistNames, d.failure FROM downloads d
        LEFT JOIN tracks t ON t.serverId = d.serverId AND t.userId = d.userId AND t.id = d.trackId
        WHERE d.serverId = :serverId AND d.userId = :userId AND d.state = 'Failed'
        ORDER BY t.name
        """,
    )
    fun failed(serverId: String, userId: String): Flow<List<FailedDownload>>

    @Query(
        """
        SELECT fileName FROM downloads
        WHERE serverId = :serverId AND userId = :userId AND trackId = :trackId AND state = 'Done'
        """,
    )
    suspend fun doneFileName(serverId: String, userId: String, trackId: String): String?

    // The download engine.

    /** Songs left mid-download by a crash or a stopped worker. */
    @Query("UPDATE downloads SET state = 'Queued' WHERE serverId = :serverId AND userId = :userId AND state = 'Downloading'")
    suspend fun resetInterrupted(serverId: String, userId: String)

    @Query(
        """
        UPDATE downloads SET state = 'Queued'
        WHERE serverId = :serverId AND userId = :userId AND state = 'Failed' AND attempts < :maxAttempts
        """,
    )
    suspend fun requeueRetryable(serverId: String, userId: String, maxAttempts: Int)

    @Query(
        """
        UPDATE downloads SET state = 'Queued', attempts = 0
        WHERE serverId = :serverId AND userId = :userId AND state = 'Failed'
        """,
    )
    suspend fun requeueAllFailed(serverId: String, userId: String)

    @Query(
        """
        SELECT COUNT(*) FROM downloads
        WHERE serverId = :serverId AND userId = :userId AND state = 'Failed' AND attempts < :maxAttempts
        """,
    )
    suspend fun retryableCount(serverId: String, userId: String, maxAttempts: Int): Int

    @Query(
        """
        SELECT d.trackId, t.name, d.attempts FROM downloads d
        JOIN tracks t ON t.serverId = d.serverId AND t.userId = d.userId AND t.id = d.trackId
        WHERE d.serverId = :serverId AND d.userId = :userId AND d.state = 'Queued'
        ORDER BY d.rowid LIMIT 1
        """,
    )
    suspend fun nextQueued(serverId: String, userId: String): QueuedDownload?

    /** Returns 0 when the song is no longer queued. */
    @Query(
        """
        UPDATE downloads SET state = 'Downloading'
        WHERE serverId = :serverId AND userId = :userId AND trackId = :trackId AND state = 'Queued'
        """,
    )
    suspend fun markDownloading(serverId: String, userId: String, trackId: String): Int

    /** Returns 0 when the download was removed meanwhile. */
    @Query(
        """
        UPDATE downloads SET state = 'Done', fileName = :fileName, sizeBytes = :sizeBytes, quality = :quality,
            attempts = 0, failure = NULL
        WHERE serverId = :serverId AND userId = :userId AND trackId = :trackId
        """,
    )
    suspend fun markDone(serverId: String, userId: String, trackId: String, fileName: String, sizeBytes: Long, quality: DownloadQuality): Int

    @Query(
        """
        UPDATE downloads SET state = 'Failed', attempts = :attempts, failure = :failure
        WHERE serverId = :serverId AND userId = :userId AND trackId = :trackId
        """,
    )
    suspend fun markFailed(serverId: String, userId: String, trackId: String, attempts: Int, failure: String)

    /** Done downloads whose file is gone. */
    @Query(
        """
        UPDATE downloads SET state = 'Queued', fileName = NULL, sizeBytes = NULL, quality = NULL, attempts = 0, failure = NULL
        WHERE serverId = :serverId AND userId = :userId AND trackId IN (:trackIds)
        """,
    )
    suspend fun requeue(serverId: String, userId: String, trackIds: List<String>)

    /** Cover art of every downloaded song and collection. */
    @Query(
        """
        SELECT t.imageItemId AS itemId, t.imageTag AS tag FROM downloads d
        JOIN tracks t ON t.serverId = d.serverId AND t.userId = d.userId AND t.id = d.trackId
        WHERE d.serverId = :serverId AND d.userId = :userId AND t.imageItemId IS NOT NULL AND t.imageTag IS NOT NULL
        UNION
        SELECT a.id, a.imageTag FROM download_collections c
        JOIN albums a ON a.serverId = c.serverId AND a.userId = c.userId AND a.id = c.id
        WHERE c.serverId = :serverId AND c.userId = :userId AND c.kind = 'Album' AND a.imageTag IS NOT NULL
        UNION
        SELECT p.id, p.imageTag FROM download_collections c
        JOIN playlists p ON p.serverId = c.serverId AND p.userId = c.userId AND p.id = c.id
        WHERE c.serverId = :serverId AND c.userId = :userId AND c.kind = 'Playlist' AND p.imageTag IS NOT NULL
        """,
    )
    suspend fun coverKeys(serverId: String, userId: String): List<CoverKey>

    // Progress of one collection, for its page.

    @Query("$PROGRESS AND t.albumId = :albumId")
    fun albumProgress(serverId: String, userId: String, albumId: String): Flow<CollectionProgress>

    @Query(
        """
        $PROGRESS AND t.id IN (
            SELECT trackId FROM playlist_items WHERE serverId = :serverId AND userId = :userId AND playlistId = :playlistId
        )
        """,
    )
    fun playlistProgress(serverId: String, userId: String, playlistId: String): Flow<CollectionProgress>

    @Query("$PROGRESS AND t.isFavorite = 1")
    fun favouritesProgress(serverId: String, userId: String): Flow<CollectionProgress>

    @Transaction
    suspend fun removeAll(serverId: String, userId: String) {
        removeAllCollections(serverId, userId)
        deleteAll(serverId, userId)
    }

    @Query("DELETE FROM downloads WHERE serverId = :serverId AND userId = :userId")
    suspend fun deleteAll(serverId: String, userId: String)
}
