package dev.lira.ui.account

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.auth.AuthState
import dev.lira.auth.ServerMove
import dev.lira.auth.SessionManager
import dev.lira.auth.account
import dev.lira.data.db.LibraryCounts
import dev.lira.data.jellyfin.Reachability
import dev.lira.data.jellyfin.ServerReachability
import dev.lira.library.LibraryRepository
import dev.lira.sync.SyncRunner
import dev.lira.sync.SyncStatus
import dev.lira.ui.stateIn
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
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
    library: LibraryRepository,
) : ViewModel() {
    val session = checkNotNull(sessionManager.session)
    val serverUrl: StateFlow<String> = sessionManager.state
        .map { (it as? AuthState.SignedIn)?.session?.serverUrl ?: session.serverUrl }
        .stateIn(this, session.serverUrl)

    private val _addressChange = MutableStateFlow<AddressChange>(AddressChange.Idle)
    val addressChange: StateFlow<AddressChange> = _addressChange.asStateFlow()
    val reachabilityState: StateFlow<Reachability> = reachability.state
    val syncStatus: StateFlow<SyncStatus> = syncRunner.status
    val counts: StateFlow<LibraryCounts?> = library.counts(session.account)
        .stateIn(this, null)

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
        viewModelScope.launch {
            _addressChange.value = when (sessionManager.moveServer(input)) {
                ServerMove.Moved -> AddressChange.Changed
                ServerMove.InvalidAddress -> AddressChange.Failed("That isn't a valid address.")
                ServerMove.NotFound -> AddressChange.Failed("No Jellyfin server answered at that address.")
                ServerMove.DifferentServer -> AddressChange.Failed("That's a different Jellyfin server. Sign out to use another server.")
            }
        }
    }

    fun resetAddressChange() {
        _addressChange.value = AddressChange.Idle
    }

    fun signOut() {
        viewModelScope.launch { sessionManager.signOut() }
    }
}
