package dev.lira.ui.account

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.lira.data.jellyfin.Reachability
import dev.lira.sync.SyncStatus
import dev.lira.ui.components.BackButton
import org.koin.compose.viewmodel.koinViewModel

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AccountScreen(onBack: () -> Unit, onDownloads: () -> Unit, viewModel: AccountViewModel = koinViewModel()) {
    val session = viewModel.session
    val reachability by viewModel.reachabilityState.collectAsStateWithLifecycle()
    val syncStatus by viewModel.syncStatus.collectAsStateWithLifecycle()
    val counts by viewModel.counts.collectAsStateWithLifecycle()
    val serverUrl by viewModel.serverUrl.collectAsStateWithLifecycle()
    var editingAddress by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { viewModel.recheck() }

    Scaffold(topBar = { TopAppBar(title = { Text("Account") }, navigationIcon = { BackButton(onBack) }) }) { padding ->
        Column(
            modifier = Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(session.userName, style = MaterialTheme.typography.headlineMedium)
            Text(session.serverName, style = MaterialTheme.typography.titleMedium)
            Text(
                serverUrl,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            val (label, color) = when (reachability) {
                Reachability.Unknown, Reachability.Checking -> "Checking server…" to MaterialTheme.colorScheme.onSurfaceVariant
                Reachability.Reachable -> "Server reachable" to MaterialTheme.colorScheme.primary
                Reachability.Unreachable -> "Server unreachable" to MaterialTheme.colorScheme.error
            }
            Text(label, color = color, style = MaterialTheme.typography.bodyMedium)
            Row {
                TextButton(onClick = viewModel::recheck, enabled = reachability != Reachability.Checking) { Text("Check again") }
                TextButton(onClick = { editingAddress = true }) { Text("Change address") }
            }

            Text("Library", style = MaterialTheme.typography.titleMedium)
            counts?.let {
                Text(
                    "${it.artists} artists · ${it.albums} albums · ${it.tracks} songs · ${it.playlists} playlists",
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
            when (val status = syncStatus) {
                is SyncStatus.Running -> Text("Syncing…", style = MaterialTheme.typography.bodyMedium)
                is SyncStatus.Failed -> Text(
                    "Last sync failed: ${status.reason}",
                    color = MaterialTheme.colorScheme.error,
                    style = MaterialTheme.typography.bodyMedium,
                )
                SyncStatus.Idle -> Unit
            }
            TextButton(onClick = viewModel::syncNow, enabled = syncStatus !is SyncStatus.Running) { Text("Sync now") }

            OutlinedButton(onClick = onDownloads) { Text("Downloads and storage") }

            OutlinedButton(onClick = viewModel::signOut) { Text("Sign out") }
        }
    }

    if (editingAddress) {
        ChangeAddressDialog(
            current = serverUrl,
            viewModel = viewModel,
            onDismiss = {
                editingAddress = false
                viewModel.resetAddressChange()
            },
        )
    }
}

/** For a server that moved: the account, its library and downloads stay. */
@Composable
private fun ChangeAddressDialog(current: String, viewModel: AccountViewModel, onDismiss: () -> Unit) {
    val change by viewModel.addressChange.collectAsStateWithLifecycle()
    var input by remember { mutableStateOf(current) }
    LaunchedEffect(change) { if (change == AddressChange.Changed) onDismiss() }
    val checking = change == AddressChange.Checking

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Server address") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Use this when your server moved to a new address. Your library and downloads stay on the phone.")
                OutlinedTextField(
                    value = input,
                    onValueChange = {
                        input = it
                        viewModel.resetAddressChange()
                    },
                    singleLine = true,
                    enabled = !checking,
                    isError = change is AddressChange.Failed,
                    supportingText = (change as? AddressChange.Failed)?.let { { Text(it.reason) } },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { viewModel.changeAddress(input) }),
                )
            }
        },
        confirmButton = {
            TextButton(onClick = { viewModel.changeAddress(input) }, enabled = !checking && input.isNotBlank()) {
                Text(if (checking) "Checking…" else "Save")
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
