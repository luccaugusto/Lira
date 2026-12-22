package dev.lira.ui.signin

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.koin.compose.viewmodel.koinViewModel

@Composable
fun SignInScreen(viewModel: SignInViewModel = koinViewModel()) {
    val state by viewModel.state.collectAsStateWithLifecycle()

    Column(
        modifier = Modifier
            .fillMaxSize()
            .safeDrawingPadding()
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Column(
            modifier = Modifier.widthIn(max = 420.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Text("Lira", style = MaterialTheme.typography.displaySmall)

            when (state.step) {
                SignInStep.Server -> ServerStep(state, viewModel)
                SignInStep.Credentials -> CredentialsStep(state, viewModel)
                SignInStep.QuickConnect -> QuickConnectStep(state, viewModel)
            }

            state.error?.let {
                Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
            }
        }
    }
}

@Composable
private fun ColumnScope.ServerStep(state: SignInUiState, viewModel: SignInViewModel) {
    Text("Enter the address of your Jellyfin server.", style = MaterialTheme.typography.bodyLarge)
    OutlinedTextField(
        value = state.serverInput,
        onValueChange = viewModel::onServerInputChange,
        label = { Text("Server address") },
        placeholder = { Text("music.example.com") },
        singleLine = true,
        enabled = !state.busy,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
        keyboardActions = KeyboardActions(onGo = { viewModel.connect() }),
        modifier = Modifier.fillMaxWidth(),
    )
    PrimaryButton("Continue", busy = state.busy, enabled = state.serverInput.isNotBlank(), onClick = viewModel::connect)
}

@Composable
private fun ColumnScope.CredentialsStep(state: SignInUiState, viewModel: SignInViewModel) {
    val server = state.server ?: return
    Text(server.name, style = MaterialTheme.typography.titleLarge)
    Text(server.baseUrl, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)

    OutlinedTextField(
        value = state.username,
        onValueChange = viewModel::onUsernameChange,
        label = { Text("Username") },
        singleLine = true,
        enabled = !state.busy,
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
        modifier = Modifier.fillMaxWidth(),
    )
    OutlinedSecureTextField(
        state = viewModel.password,
        label = { Text("Password") },
        enabled = !state.busy,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Done),
        onKeyboardAction = { viewModel.signIn() },
        modifier = Modifier.fillMaxWidth(),
    )
    PrimaryButton("Sign in", busy = state.busy, enabled = state.username.isNotBlank(), onClick = viewModel::signIn)

    if (state.quickConnectAvailable) {
        OutlinedButton(
            onClick = viewModel::startQuickConnect,
            enabled = !state.busy,
            modifier = Modifier.fillMaxWidth(),
        ) { Text("Use Quick Connect") }
    }
    TextButton(onClick = viewModel::changeServer, enabled = !state.busy) { Text("Change server") }
}

@Composable
private fun ColumnScope.QuickConnectStep(state: SignInUiState, viewModel: SignInViewModel) {
    Text(
        "In Jellyfin on another device, open your profile, choose Quick Connect and enter this code:",
        style = MaterialTheme.typography.bodyLarge,
    )
    val code = state.quickConnectCode
    if (code == null) {
        CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
    } else {
        Text(
            code,
            style = MaterialTheme.typography.displayMedium,
            fontFamily = FontFamily.Monospace,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )
        Text(
            "Waiting for approval…",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )
    }
    TextButton(onClick = viewModel::cancelQuickConnect) { Text("Cancel") }
}

@Composable
private fun PrimaryButton(text: String, busy: Boolean, enabled: Boolean, onClick: () -> Unit) {
    Button(onClick = onClick, enabled = enabled && !busy, modifier = Modifier.fillMaxWidth().height(48.dp)) {
        if (busy) {
            CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
        } else {
            Text(text)
        }
    }
}
