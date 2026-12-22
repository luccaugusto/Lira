package dev.lira.ui.account

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.auth.SessionManager
import dev.lira.data.db.LibraryCounts
import dev.lira.data.jellyfin.Reachability
import dev.lira.data.jellyfin.ServerReachability
import dev.lira.library.LibraryRepository
import dev.lira.sync.SyncRunner
import dev.lira.sync.SyncStatus
import dev.lira.sync.account
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch

class AccountViewModel(
    private val sessionManager: SessionManager,
    private val reachability: ServerReachability,
    private val syncRunner: SyncRunner,
    library: LibraryRepository,
) : ViewModel() {
    val session = checkNotNull(sessionManager.session)
    val reachabilityState: StateFlow<Reachability> = reachability.state
    val syncStatus: StateFlow<SyncStatus> = syncRunner.status
    val counts: StateFlow<LibraryCounts?> = library.counts(session.account)
        .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), null)

    fun recheck() {
        viewModelScope.launch { reachability.check() }
    }

    fun syncNow() = syncRunner.request(session.account)

    fun signOut() {
        viewModelScope.launch { sessionManager.signOut() }
    }
}
