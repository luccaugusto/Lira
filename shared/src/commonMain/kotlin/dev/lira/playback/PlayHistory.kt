package dev.lira.playback

import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import dev.lira.data.db.PendingPlayEntity
import dev.lira.data.db.PlayHistoryDao
import dev.lira.data.jellyfin.Connectivity
import dev.lira.data.jellyfin.JellyfinClient
import dev.lira.data.jellyfin.onNetwork
import dev.lira.sync.Account
import dev.lira.sync.SyncRunner
import dev.lira.sync.account
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import org.jellyfin.sdk.api.client.exception.InvalidStatusException
import org.jellyfin.sdk.api.client.extensions.userDataApi
import java.io.IOException
import java.time.Instant
import java.time.LocalDateTime
import java.time.ZoneOffset
import java.util.UUID
import kotlin.time.Duration.Companion.seconds

/** Where finished plays are sent to count as played. */
interface PlayHistoryServer {
    /** Counts one play of [trackId] at [playedAt] (epoch ms). Throws when the play should be sent again later. */
    suspend fun markPlayed(trackId: String, playedAt: Long)
}

class JellyfinPlayHistoryServer(private val client: JellyfinClient) : PlayHistoryServer {
    override suspend fun markPlayed(trackId: String, playedAt: Long) {
        // Jellyfin stores play dates in UTC; given a date, it also adds one to the play count.
        val date = LocalDateTime.ofInstant(Instant.ofEpochMilli(playedAt), ZoneOffset.UTC)
        try {
            withTimeoutOrNull(SEND_TIMEOUT) {
                onNetwork { client.api.userDataApi.markPlayedItem(itemId = UUID.fromString(trackId), datePlayed = date) }
            } ?: throw IOException("The server didn't answer.")
        } catch (e: InvalidStatusException) {
            // The song was deleted from the server: nothing left to count.
            if (e.status != 404) throw e
        }
    }

    private companion object {
        val SEND_TIMEOUT = 15.seconds
    }
}

/** Plays the server couldn't be told about, kept on the device until they can be sent. */
class PlayHistory(private val dao: PlayHistoryDao, private val server: PlayHistoryServer) {
    private val mutex = Mutex()

    suspend fun record(account: Account, trackId: String, playedAt: Long) = safely {
        dao.add(PendingPlayEntity(serverId = account.serverId, userId = account.userId, trackId = trackId, playedAt = playedAt))
    }

    /** Sends [account]'s pending plays, oldest first, until one fails; the rest wait for the next try. */
    suspend fun send(account: Account) = safely {
        mutex.withLock {
            while (true) {
                val batch = dao.oldest(account.serverId, account.userId, BATCH)
                if (batch.isEmpty()) break
                for (play in batch) {
                    server.markPlayed(play.trackId, play.playedAt)
                    dao.delete(play.id)
                }
            }
        }
    }

    /** Play history must never take the app down, e.g. offline or when the account is signed out meanwhile. */
    private suspend fun safely(block: suspend () -> Unit) {
        try {
            block()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
        }
    }

    private companion object {
        const val BATCH = 50
    }
}

/** Sends the [PlayHistory] when the app starts online, when the server can be reached again and after each sync. */
class PlayHistoryUploader(history: PlayHistory, sessionManager: SessionManager, connectivity: Connectivity, syncRunner: SyncRunner) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    init {
        scope.launch {
            combine(sessionManager.state.map { (it as? AuthState.SignedIn)?.session?.account }, connectivity.online) { account, online ->
                account?.takeIf { online }
            }.distinctUntilChanged().collect { account -> account?.let { history.send(it) } }
        }
        syncRunner.onSynced { account -> scope.launch { history.send(account) } }
    }
}
