package dev.lira.auth

import dev.lira.data.db.AccountDao
import dev.lira.data.db.ServerEntity
import dev.lira.data.db.UserEntity
import dev.lira.data.jellyfin.JellyfinClient
import dev.lira.data.jellyfin.JellyfinConnector
import dev.lira.data.jellyfin.ServerLookup
import dev.lira.data.jellyfin.ServerReachability
import dev.lira.data.jellyfin.onNetwork
import dev.lira.sync.SyncRunner
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import org.jellyfin.sdk.api.client.exception.ApiClientException
import org.jellyfin.sdk.api.client.extensions.sessionApi
import kotlin.time.Duration.Companion.seconds

sealed interface AuthState {
    data object Loading : AuthState
    data object SignedOut : AuthState
    data class SignedIn(val session: Session) : AuthState
}

sealed interface ServerMove {
    data object Moved : ServerMove
    data object InvalidAddress : ServerMove
    data object NotFound : ServerMove
    data object DifferentServer : ServerMove
}

/** Owns the signed-in account: restoring it on start, signing in and signing out. */
class SessionManager(
    private val store: SessionStore,
    private val client: JellyfinClient,
    private val connector: JellyfinConnector,
    private val accounts: AccountDao,
    private val reachability: ServerReachability,
    private val syncRunner: SyncRunner,
) {
    private val _state = MutableStateFlow<AuthState>(AuthState.Loading)
    val state: StateFlow<AuthState> = _state.asStateFlow()

    private val _account = MutableStateFlow<Account?>(null)

    /** The signed-in account, null while restoring and when signed out. A new server address is not a new account. */
    val account: StateFlow<Account?> = _account.asStateFlow()

    val session: Session? get() = (state.value as? AuthState.SignedIn)?.session

    private val restoring = Mutex()

    /** Restores the saved account if nothing has yet, and returns the signed-in session. */
    suspend fun ensureRestored(): Session? {
        restoring.withLock { if (state.value == AuthState.Loading) restore() }
        return session
    }

    private suspend fun restore() {
        val session = store.load()
        if (session == null) {
            _state.value = AuthState.SignedOut
        } else {
            setSignedIn(session)
        }
    }

    suspend fun signIn(session: Session) {
        accounts.saveAccount(
            ServerEntity(id = session.serverId, url = session.serverUrl, name = session.serverName),
            UserEntity(serverId = session.serverId, id = session.userId, name = session.userName),
        )
        store.save(session)
        setSignedIn(session)
    }

    /**
     * Moves the signed-in account to the address [input] when the same server answers there, keeping the account's
     * library and downloads, then checks and syncs it there.
     */
    suspend fun moveServer(input: String): ServerMove {
        val session = session ?: return ServerMove.NotFound
        return when (val lookup = connector.findServer(input)) {
            ServerLookup.InvalidAddress -> ServerMove.InvalidAddress
            ServerLookup.NotFound -> ServerMove.NotFound
            is ServerLookup.Found -> if (lookup.server.id != session.serverId) {
                ServerMove.DifferentServer
            } else {
                changeServerUrl(lookup.server.baseUrl)
                reachability.check()
                syncRunner.request(session.account)
                ServerMove.Moved
            }
        }
    }

    private suspend fun changeServerUrl(url: String) {
        val session = session ?: return
        val updated = session.copy(serverUrl = url)
        accounts.upsertServer(ServerEntity(id = updated.serverId, url = url, name = updated.serverName))
        store.save(updated)
        setSignedIn(updated)
    }

    private fun setSignedIn(session: Session) {
        client.use(session)
        _state.value = AuthState.SignedIn(session)
        _account.value = session.account
    }

    /** Ends the session on the server when it can be reached, and deletes the account's local data either way. */
    suspend fun signOut() {
        val session = session ?: return
        syncRunner.cancel()
        withTimeoutOrNull(SIGN_OUT_TIMEOUT) {
            try {
                onNetwork { client.api.sessionApi.reportSessionEnded() }
            } catch (_: ApiClientException) {
            }
        }
        accounts.deleteAccount(session.serverId, session.userId)
        store.clear()
        client.clear()
        reachability.reset()
        _state.value = AuthState.SignedOut
        _account.value = null
    }

    private companion object {
        val SIGN_OUT_TIMEOUT = 5.seconds
    }
}
