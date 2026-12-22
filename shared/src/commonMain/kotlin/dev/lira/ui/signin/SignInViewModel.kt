package dev.lira.ui.signin

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.auth.SessionManager
import dev.lira.data.jellyfin.JellyfinConnector
import dev.lira.data.jellyfin.QuickConnectState
import dev.lira.data.jellyfin.ServerInfo
import dev.lira.data.jellyfin.ServerLookup
import dev.lira.data.jellyfin.SignInResult
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

enum class SignInStep { Server, Credentials, QuickConnect }

data class SignInUiState(
    val step: SignInStep = SignInStep.Server,
    val serverInput: String = "",
    val server: ServerInfo? = null,
    val quickConnectAvailable: Boolean = false,
    val username: String = "",
    val quickConnectCode: String? = null,
    val busy: Boolean = false,
    val error: String? = null,
)

class SignInViewModel(
    private val connector: JellyfinConnector,
    private val sessionManager: SessionManager,
) : ViewModel() {
    val password = TextFieldState()

    private val _state = MutableStateFlow(SignInUiState())
    val state: StateFlow<SignInUiState> = _state.asStateFlow()

    private var quickConnectJob: Job? = null

    fun onServerInputChange(value: String) = _state.update { it.copy(serverInput = value, error = null) }
    fun onUsernameChange(value: String) = _state.update { it.copy(username = value, error = null) }

    fun connect() {
        if (_state.value.busy) return
        _state.update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            when (val lookup = connector.findServer(_state.value.serverInput)) {
                is ServerLookup.Found -> {
                    val quickConnect = connector.isQuickConnectEnabled(lookup.server)
                    _state.update {
                        it.copy(
                            step = SignInStep.Credentials,
                            server = lookup.server,
                            quickConnectAvailable = quickConnect,
                            busy = false,
                        )
                    }
                }
                ServerLookup.InvalidAddress -> fail("That doesn't look like a server address.")
                ServerLookup.NotFound -> fail("No Jellyfin server answered at that address.")
            }
        }
    }

    fun signIn() {
        val current = _state.value
        val server = current.server ?: return
        if (current.busy || current.username.isBlank()) return
        _state.update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            handle(connector.signIn(server, current.username.trim(), password.text.toString()))
        }
    }

    fun startQuickConnect() {
        val server = _state.value.server ?: return
        quickConnectJob?.cancel()
        _state.update { it.copy(step = SignInStep.QuickConnect, quickConnectCode = null, error = null) }
        quickConnectJob = viewModelScope.launch {
            try {
                connector.quickConnect(server).collect { qc ->
                    when (qc) {
                        is QuickConnectState.Waiting -> _state.update { it.copy(quickConnectCode = qc.code) }
                        is QuickConnectState.Done -> {
                            _state.update { it.copy(busy = true) }
                            handle(qc.result)
                            if (qc.result !is SignInResult.Success) {
                                _state.update { it.copy(step = SignInStep.Credentials) }
                            }
                        }
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                _state.update { it.copy(step = SignInStep.Credentials, quickConnectCode = null) }
                fail("Quick Connect stopped. Try again or sign in with your password.")
            }
        }
    }

    fun cancelQuickConnect() {
        quickConnectJob?.cancel()
        quickConnectJob = null
        _state.update { it.copy(step = SignInStep.Credentials, quickConnectCode = null, busy = false) }
    }

    fun changeServer() {
        quickConnectJob?.cancel()
        _state.update {
            SignInUiState(serverInput = it.serverInput)
        }
    }

    private suspend fun handle(result: SignInResult) {
        when (result) {
            is SignInResult.Success -> {
                sessionManager.signIn(result.session)
                // This view model outlives the session, so the next sign-out must find a fresh form.
                _state.value = SignInUiState()
                password.clearText()
            }
            SignInResult.InvalidCredentials -> fail("Wrong username or password.")
            SignInResult.Unreachable -> fail("Couldn't reach the server. Check your connection.")
            is SignInResult.Failed -> fail(result.reason)
        }
    }

    private fun fail(message: String) = _state.update { it.copy(busy = false, error = message) }
}
