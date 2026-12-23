package dev.lira.connectivity

import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import dev.lira.data.jellyfin.Reachability
import dev.lira.data.jellyfin.ServerReachability
import dev.lira.sync.SyncRunner
import dev.lira.sync.SyncStatus
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlin.time.Duration
import kotlin.time.Duration.Companion.minutes
import kotlin.time.Duration.Companion.seconds

/** Whether the device has a usable network connection. Provided by the platform. */
interface NetworkMonitor {
    val isConnected: StateFlow<Boolean>
}

/**
 * Whether the signed-in account's server can be used right now. Offline means no network, or a server that didn't
 * answer the last check; until a check says otherwise the server counts as reachable.
 *
 * The server is checked when the network comes back, when a sync fails and on [recheck], and again with growing
 * waits while it can't be reached.
 */
class Connectivity(
    private val network: NetworkMonitor,
    private val reachability: ServerReachability,
    sessionManager: SessionManager,
    syncRunner: SyncRunner,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    // Checking keeps the last answer, so a retry doesn't flip the UI back and forth.
    private val serverUp: StateFlow<Boolean> = reachability.state
        .filter { it != Reachability.Checking }
        .map { it != Reachability.Unreachable }
        .stateIn(scope, SharingStarted.Eagerly, true)

    val online: StateFlow<Boolean> = combine(network.isConnected, serverUp) { connected, up -> connected && up }
        .stateIn(scope, SharingStarted.Eagerly, network.isConnected.value)

    init {
        val active = combine(sessionManager.state.map { it is AuthState.SignedIn }, network.isConnected) { signedIn, connected ->
            signedIn && connected
        }.distinctUntilChanged()
        scope.launch {
            active.collect { if (it) reachability.check() }
        }
        scope.launch {
            combine(active, serverUp) { isActive, up -> isActive && !up }.distinctUntilChanged().collectLatest { down ->
                if (down) retryWhileUnreachable()
            }
        }
        scope.launch {
            syncRunner.status.filterIsInstance<SyncStatus.Failed>().collect { recheck() }
        }
        syncRunner.onSynced { reachability.markReachable() }
    }

    /** Checks the server again, e.g. after a request to it failed. */
    fun recheck() {
        scope.launch { reachability.check() }
    }

    /** Checks the server now and returns whether the app is online. */
    suspend fun checkNow(): Boolean = network.isConnected.value && reachability.check() == Reachability.Reachable

    /** Cancelled as soon as the server answers or the network goes away. */
    private suspend fun retryWhileUnreachable() {
        var wait: Duration = FIRST_RETRY
        while (true) {
            delay(wait)
            reachability.check()
            wait = (wait * 2).coerceAtMost(MAX_RETRY)
        }
    }

    private companion object {
        val FIRST_RETRY = 15.seconds
        val MAX_RETRY = 2.minutes
    }
}
