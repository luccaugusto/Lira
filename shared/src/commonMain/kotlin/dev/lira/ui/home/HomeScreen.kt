package dev.lira.ui.home

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.lira.auth.Session
import dev.lira.data.jellyfin.Reachability
import org.koin.compose.viewmodel.koinViewModel

@Composable
fun HomeScreen(session: Session, viewModel: HomeViewModel = koinViewModel()) {
    val reachability by viewModel.reachabilityState.collectAsStateWithLifecycle()
    LaunchedEffect(session) { viewModel.recheck() }

    Column(
        modifier = Modifier.fillMaxSize().safeDrawingPadding().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text("Hi, ${session.userName}", style = MaterialTheme.typography.headlineMedium)
        Text(session.serverName, style = MaterialTheme.typography.titleMedium)
        Text(
            session.serverUrl,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )

        val (label, color) = when (reachability) {
            Reachability.Unknown, Reachability.Checking -> "Checking server…" to MaterialTheme.colorScheme.onSurfaceVariant
            Reachability.Reachable -> "Server reachable" to MaterialTheme.colorScheme.primary
            Reachability.Unreachable -> "Server unreachable" to MaterialTheme.colorScheme.error
        }
        Text(label, color = color, style = MaterialTheme.typography.bodyMedium)
        TextButton(onClick = viewModel::recheck, enabled = reachability != Reachability.Checking) { Text("Check again") }

        OutlinedButton(onClick = viewModel::signOut) { Text("Sign out") }
    }
}
