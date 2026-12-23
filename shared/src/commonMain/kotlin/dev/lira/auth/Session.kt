package dev.lira.auth

import kotlinx.serialization.Serializable

/** A signed-in Jellyfin account: everything needed to talk to the server as that user. */
@Serializable
data class Session(
    val serverId: String,
    val serverUrl: String,
    val serverName: String,
    val userId: String,
    val userName: String,
    val accessToken: String,
)

/** Keeps the current [Session] across app restarts, encrypted at rest by the platform. */
interface SessionStore {
    suspend fun load(): Session?
    suspend fun save(session: Session)
    suspend fun clear()
}

/** Whose library: every row in the database belongs to one account. */
data class Account(val serverId: String, val userId: String)

val Session.account: Account get() = Account(serverId, userId)
