package dev.lira.ui.home

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.auth.SessionManager
import dev.lira.data.jellyfin.Reachability
import dev.lira.data.jellyfin.ServerReachability
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

class HomeViewModel(
    private val sessionManager: SessionManager,
    private val reachability: ServerReachability,
) : ViewModel() {
    val reachabilityState: StateFlow<Reachability> = reachability.state

    fun recheck() {
        viewModelScope.launch { reachability.check() }
    }

    fun signOut() {
        viewModelScope.launch { sessionManager.signOut() }
    }
}
