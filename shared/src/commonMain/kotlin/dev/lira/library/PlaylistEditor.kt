package dev.lira.library

import dev.lira.auth.Account
import dev.lira.data.db.LibraryDao
import dev.lira.data.db.PlaylistEntity

/** Why the server didn't make a playlist change, in words for the user. */
class PlaylistEditException(message: String) : Exception(message)

/** Edits the signed-in user's playlists on the server. Failures are [PlaylistEditException]s. */
interface PlaylistServer {
    /** Creates a music playlist holding [trackIds] and returns its id. */
    suspend fun create(userId: String, name: String, trackIds: List<String>): String

    /** Appends [trackIds] to the end of the playlist. */
    suspend fun add(userId: String, playlistId: String, trackIds: List<String>)
}

/**
 * Creates playlists and adds songs to them on the server, then mirrors the change on the device so it shows
 * before the next sync. Needs the server: the calls throw [PlaylistEditException] when it can't be reached or refuses the change.
 */
class PlaylistEditor(private val server: PlaylistServer, private val dao: LibraryDao) {

    /** Returns the new playlist's id. */
    suspend fun create(account: Account, name: String, trackIds: List<String> = emptyList()): String {
        val id = server.create(account.userId, name, trackIds)
        dao.upsertPlaylists(listOf(PlaylistEntity(account.serverId, account.userId, id, name, name, imageTag = null)))
        dao.appendPlaylistItems(account.serverId, account.userId, id, trackIds)
        return id
    }

    suspend fun add(account: Account, playlistId: String, trackIds: List<String>) {
        server.add(account.userId, playlistId, trackIds)
        dao.appendPlaylistItems(account.serverId, account.userId, playlistId, trackIds)
    }
}
