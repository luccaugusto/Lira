package dev.lira.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.lira.auth.AuthState
import dev.lira.ui.signin.SignInScreen
import org.koin.compose.viewmodel.koinViewModel

@Composable
fun LiraApp(viewModel: AppViewModel = koinViewModel()) {
    val authState by viewModel.authState.collectAsStateWithLifecycle()

    Surface(Modifier.fillMaxSize()) {
        when (val state = authState) {
            AuthState.Loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                CircularProgressIndicator()
            }
            AuthState.SignedOut -> SignInScreen()
            is AuthState.SignedIn -> key(state.session) { MainScreen() }
        }
    }
}
