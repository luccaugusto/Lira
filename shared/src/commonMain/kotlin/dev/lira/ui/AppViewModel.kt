package dev.lira.ui

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import dev.lira.sync.SyncRunner
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.launch

class AppViewModel(sessionManager: SessionManager, syncRunner: SyncRunner) : ViewModel() {
    val authState: StateFlow<AuthState> = sessionManager.state

    init {
        viewModelScope.launch { sessionManager.ensureRestored() }
        // Syncs once when the app starts signed in and again after each sign-in.
        viewModelScope.launch {
            sessionManager.account.filterNotNull().collect { syncRunner.request(it) }
        }
    }
}
