package dev.lira.ui.account

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import dev.lira.data.db.LibraryCounts
import dev.lira.data.jellyfin.JellyfinConnector
import dev.lira.data.jellyfin.Reachability
import dev.lira.data.jellyfin.ServerLookup
import dev.lira.data.jellyfin.ServerReachability
import dev.lira.library.LibraryRepository
import dev.lira.sync.SyncRunner
import dev.lira.sync.SyncStatus
import dev.lira.sync.account
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch

sealed interface AddressChange {
    data object Idle : AddressChange
    data object Checking : AddressChange
    data class Failed(val reason: String) : AddressChange
    data object Changed : AddressChange
}

class AccountViewModel(
    private val sessionManager: SessionManager,
    private val reachability: ServerReachability,
    private val syncRunner: SyncRunner,
    private val connector: JellyfinConnector,
    library: LibraryRepository,
) : ViewModel() {
    val session = checkNotNull(sessionManager.session)
    val serverUrl: StateFlow<String> = sessionManager.state
        .map { (it as? AuthState.SignedIn)?.session?.serverUrl ?: session.serverUrl }
        .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), session.serverUrl)

    private val _addressChange = MutableStateFlow<AddressChange>(AddressChange.Idle)
    val addressChange: StateFlow<AddressChange> = _addressChange.asStateFlow()
    val reachabilityState: StateFlow<Reachability> = reachability.state
    val syncStatus: StateFlow<SyncStatus> = syncRunner.status
    val counts: StateFlow<LibraryCounts?> = library.counts(session.account)
        .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), null)

    fun recheck() {
        viewModelScope.launch { reachability.check() }
    }

    fun syncNow() = syncRunner.request(session.account)

    /**
     * Moves the account to the address [input] when the same server answers there, so a server that moved keeps
     * the account's downloads and library.
     */
    fun changeAddress(input: String) {
        if (_addressChange.value == AddressChange.Checking) return
        _addressChange.value = AddressChange.Checking
        viewModelScope.launch { _addressChange.value = moveTo(input) }
    }

    private suspend fun moveTo(input: String): AddressChange {
        val failure = when (val lookup = connector.findServer(input)) {
            ServerLookup.InvalidAddress -> "That isn't a valid address."
            ServerLookup.NotFound -> "No Jellyfin server answered at that address."
            is ServerLookup.Found -> if (lookup.server.id != session.serverId) {
                "That's a different Jellyfin server. Sign out to use another server."
            } else {
                sessionManager.changeServerUrl(lookup.server.baseUrl)
                reachability.check()
                syncRunner.request(session.account)
                null
            }
        }
        return failure?.let(AddressChange::Failed) ?: AddressChange.Changed
    }

    fun resetAddressChange() {
        _addressChange.value = AddressChange.Idle
    }

    fun signOut() {
        viewModelScope.launch { sessionManager.signOut() }
    }
}
