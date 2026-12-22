package dev.lira.ui

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import dev.lira.sync.SyncRunner
import dev.lira.sync.account
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

class AppViewModel(sessionManager: SessionManager, syncRunner: SyncRunner) : ViewModel() {
    val authState: StateFlow<AuthState> = sessionManager.state

    init {
        if (sessionManager.state.value == AuthState.Loading) {
            viewModelScope.launch { sessionManager.restore() }
        }
        // Syncs once when the app starts signed in and again after each sign-in.
        viewModelScope.launch {
            sessionManager.state
                .filterIsInstance<AuthState.SignedIn>()
                .map { it.session }
                .distinctUntilChanged()
                .collect { syncRunner.request(it.account) }
        }
    }
}
