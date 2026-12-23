package dev.lira.playback

import dev.lira.auth.Account
import dev.lira.auth.SessionManager
import dev.lira.connectivity.Connectivity
import dev.lira.data.db.PendingPlayEntity
import dev.lira.data.db.PlayHistoryDao
import dev.lira.sync.SyncRunner
import dev.lira.util.ignoringFailures
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/** Where finished plays are sent to count as played. */
interface PlayHistoryServer {
    /** Counts one play of [trackId] at [playedAt] (epoch ms). Throws when the play should be sent again later. */
    suspend fun markPlayed(trackId: String, playedAt: Long)
}

/**
 * Plays the server couldn't be told about, kept on the device until they can be sent. Failures are dropped: play
 * history must never take the app down, e.g. offline or when the account is signed out meanwhile.
 */
class PlayHistory(private val dao: PlayHistoryDao, private val server: PlayHistoryServer) {
    private val mutex = Mutex()

    suspend fun record(account: Account, trackId: String, playedAt: Long) {
        ignoringFailures {
            dao.add(PendingPlayEntity(serverId = account.serverId, userId = account.userId, trackId = trackId, playedAt = playedAt))
        }
    }

    /** Sends [account]'s pending plays, oldest first, until one fails; the rest wait for the next try. */
    suspend fun send(account: Account) {
        ignoringFailures {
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
            combine(sessionManager.account, connectivity.online) { account, online ->
                account?.takeIf { online }
            }.distinctUntilChanged().collect { account -> account?.let { history.send(it) } }
        }
        syncRunner.onSynced { account -> scope.launch { history.send(account) } }
    }
}
