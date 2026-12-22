package dev.lira.sync

import dev.lira.data.db.LibraryDao
import dev.lira.data.db.PlaylistItemEntity
import dev.lira.data.db.SyncStateEntity
import dev.lira.data.jellyfin.toAlbum
import dev.lira.data.jellyfin.toAlbumCredits
import dev.lira.data.jellyfin.toArtist
import dev.lira.data.jellyfin.toPlaylist
import dev.lira.data.jellyfin.toTrack
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.jellyfin.sdk.api.client.exception.ApiClientException
import org.jellyfin.sdk.model.api.BaseItemDto
import kotlin.time.Clock
import kotlin.time.Duration.Companion.days
import kotlin.time.Duration.Companion.minutes

sealed interface SyncStatus {
    data object Idle : SyncStatus

    /** [done] of [total] items of [kind] fetched; [total] is 0 until the server has said. */
    data class Running(val firstSync: Boolean, val kind: LibraryKind?, val done: Int, val total: Int) : SyncStatus

    /** The last sync stopped, usually because the server could not be reached. */
    data class Failed(val reason: String) : SyncStatus
}

/**
 * Copies one account's library from the server into the database.
 *
 * The first sync loads everything. Later syncs fetch only what the server saved since the previous one,
 * plus every favourite flag and playlist's contents, which change without the item being saved.
 * Once a week a sync also compares every id with the server, to remove deleted items and fetch any that were missed.
 */
class LibrarySync(
    private val source: LibrarySource,
    private val dao: LibraryDao,
    private val now: () -> Long = { Clock.System.now().toEpochMilliseconds() },
) {
    private val _status = MutableStateFlow<SyncStatus>(SyncStatus.Idle)
    val status: StateFlow<SyncStatus> = _status.asStateFlow()

    private val mutex = Mutex()

    /** Returns false when the sync failed; [status] then says why. Calls made while a sync is running wait for it. */
    suspend fun sync(account: Account): Boolean = mutex.withLock {
        try {
            run(account)
            _status.value = SyncStatus.Idle
            true
        } catch (e: CancellationException) {
            _status.value = SyncStatus.Idle
            throw e
        } catch (_: ApiClientException) {
            _status.value = SyncStatus.Failed("Couldn't reach the server.")
            false
        } catch (e: Exception) {
            // A sync must never take the app down, e.g. when the account is signed out while it runs.
            _status.value = SyncStatus.Failed(e.message ?: e::class.simpleName.orEmpty())
            false
        }
    }

    private suspend fun run(account: Account) {
        val startedAt = now()
        val state = dao.syncState(account.serverId, account.userId)
        val changesSince = state?.changesSince
        val firstSync = changesSince == null
        val checkAll = !firstSync && (state.lastDeletionCheck?.let { startedAt - it >= DELETION_CHECK_INTERVAL } ?: true)
        _status.value = SyncStatus.Running(firstSync, null, 0, 0)

        var serverTime: Long? = null
        val kinds = if (firstSync || checkAll) LibraryKind.entries else LibraryKind.entries - LibraryKind.Artists
        for (kind in kinds) {
            val since = if (kind == LibraryKind.Artists) null else changesSince?.minus(OVERLAP)
            var start = 0
            do {
                val page = source.items(kind, start, PAGE_SIZE, since)
                if (serverTime == null) serverTime = page.serverTime
                save(account, kind, page.items)
                start += page.items.size
                _status.value = SyncStatus.Running(firstSync, kind, start, page.total)
            } while (page.items.isNotEmpty() && start < page.total)
        }

        if (checkAll) reconcile(account)

        dao.missingArtistIds(account.serverId, account.userId).chunked(ID_CHUNK).forEach { ids ->
            save(account, LibraryKind.Artists, source.itemsByIds(LibraryKind.Artists, ids))
        }

        _status.value = SyncStatus.Running(firstSync, null, 0, 0)
        for (playlistId in dao.playlistIds(account.serverId, account.userId)) {
            val items = source.playlistTrackIds(playlistId).mapIndexed { position, trackId ->
                PlaylistItemEntity(account.serverId, account.userId, playlistId, position, trackId)
            }
            dao.replacePlaylistItems(account.serverId, account.userId, playlistId, items)
        }

        dao.setFavoriteArtists(account.serverId, account.userId, source.favoriteIds(LibraryKind.Artists).toList())
        dao.setFavoriteAlbums(account.serverId, account.userId, source.favoriteIds(LibraryKind.Albums).toList())
        dao.setFavoriteTracks(account.serverId, account.userId, source.favoriteIds(LibraryKind.Tracks).toList())

        dao.saveSyncState(
            SyncStateEntity(
                serverId = account.serverId,
                userId = account.userId,
                // The server's own clock, so a phone clock that is off cannot make later syncs skip changes.
                changesSince = serverTime ?: startedAt,
                lastDeletionCheck = if (firstSync || checkAll) startedAt else state.lastDeletionCheck,
            ),
        )
    }

    /** Deletes what the server no longer has and fetches what an earlier sync missed. */
    private suspend fun reconcile(account: Account) {
        for (kind in LibraryKind.entries) {
            val remote = source.ids(kind)
            val local = localIds(account, kind).toSet()
            (local - remote).chunked(ID_CHUNK).forEach { delete(account, kind, it) }
            (remote - local).chunked(ID_CHUNK).forEach { save(account, kind, source.itemsByIds(kind, it)) }
        }
    }

    private suspend fun save(account: Account, kind: LibraryKind, items: List<BaseItemDto>) {
        if (items.isEmpty()) return
        when (kind) {
            LibraryKind.Artists -> dao.upsertArtists(items.map { it.toArtist(account) })
            LibraryKind.Albums -> dao.saveAlbums(
                account.serverId,
                account.userId,
                items.map { it.toAlbum(account) },
                items.flatMap { it.toAlbumCredits(account) },
            )
            LibraryKind.Tracks -> dao.upsertTracks(items.map { it.toTrack(account) })
            LibraryKind.Playlists -> dao.upsertPlaylists(items.map { it.toPlaylist(account) })
        }
    }

    private suspend fun localIds(account: Account, kind: LibraryKind): List<String> = when (kind) {
        LibraryKind.Artists -> dao.artistIds(account.serverId, account.userId)
        LibraryKind.Albums -> dao.albumIds(account.serverId, account.userId)
        LibraryKind.Tracks -> dao.trackIds(account.serverId, account.userId)
        LibraryKind.Playlists -> dao.playlistIds(account.serverId, account.userId)
    }

    private suspend fun delete(account: Account, kind: LibraryKind, ids: List<String>) = when (kind) {
        LibraryKind.Artists -> dao.deleteArtists(account.serverId, account.userId, ids)
        LibraryKind.Albums -> dao.deleteAlbums(account.serverId, account.userId, ids)
        LibraryKind.Tracks -> dao.deleteTracks(account.serverId, account.userId, ids)
        LibraryKind.Playlists -> dao.deletePlaylists(account.serverId, account.userId, ids)
    }

    private companion object {
        const val PAGE_SIZE = 500
        const val ID_CHUNK = 200

        /** Re-fetches a little before the last sync, so items saved while it ran are not lost. */
        val OVERLAP = 5.minutes.inWholeMilliseconds
        val DELETION_CHECK_INTERVAL = 7.days.inWholeMilliseconds
    }
}
