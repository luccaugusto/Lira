package dev.lira.ui

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

class AppViewModel(sessionManager: SessionManager) : ViewModel() {
    val authState: StateFlow<AuthState> = sessionManager.state

    init {
        if (sessionManager.state.value == AuthState.Loading) {
            viewModelScope.launch { sessionManager.restore() }
        }
    }
}
