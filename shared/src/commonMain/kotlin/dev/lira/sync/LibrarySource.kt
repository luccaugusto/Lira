package dev.lira.sync

import dev.lira.auth.Session
import org.jellyfin.sdk.model.api.BaseItemDto

/** Whose library: every row in the database belongs to one account. */
data class Account(val serverId: String, val userId: String)

val Session.account: Account get() = Account(serverId, userId)

enum class LibraryKind { Artists, Albums, Tracks, Playlists }

class RemotePage(
    val items: List<BaseItemDto>,
    val total: Int,
    /** The server's clock when it answered, in epoch milliseconds, if it said. */
    val serverTime: Long?,
)

/** Reads the signed-in user's music library from the server. */
interface LibrarySource {
    /**
     * One page of items of [kind], in a stable order. With [changedSince], only items the server saved after it.
     * Artists are album artists only, and [changedSince] does not apply to them.
     */
    suspend fun items(kind: LibraryKind, start: Int, limit: Int, changedSince: Long? = null): RemotePage

    suspend fun itemsByIds(kind: LibraryKind, ids: List<String>): List<BaseItemDto>

    /** The ids of every item of [kind] in the library. */
    suspend fun ids(kind: LibraryKind): Set<String>

    suspend fun favoriteIds(kind: LibraryKind): Set<String>

    /** The playlist's track ids in playlist order, repeats included. */
    suspend fun playlistTrackIds(playlistId: String): List<String>
}
