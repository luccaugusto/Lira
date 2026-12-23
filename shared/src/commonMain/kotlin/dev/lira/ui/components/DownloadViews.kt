package dev.lira.ui.components

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.lira.data.db.DownloadState
import dev.lira.downloads.CollectionStatus
import dev.lira.downloads.Downloads
import dev.lira.playback.Playability
import kotlinx.coroutines.launch
import org.koin.compose.koinInject

/** Downloads a collection, or removes its download after asking; a ring shows how much of it is on the phone. */
@Composable
fun DownloadToggle(status: CollectionStatus?, onDownload: () -> Unit, onRemove: () -> Unit) {
    var confirmRemove by remember { mutableStateOf(false) }
    when {
        status == null -> Unit
        !status.downloaded -> IconButton(onClick = onDownload) { Icon(DownloadIcon, contentDescription = "Download") }
        else -> IconButton(onClick = { confirmRemove = true }) {
            Box(contentAlignment = Alignment.Center) {
                if (!status.complete) {
                    CircularProgressIndicator(
                        progress = { if (status.total > 0) status.done.toFloat() / status.total else 0f },
                        modifier = Modifier.size(32.dp),
                        strokeWidth = 2.dp,
                    )
                }
                Icon(
                    if (status.complete) DownloadedIcon else DownloadIcon,
                    contentDescription = if (status.complete) "Downloaded" else "Downloading",
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(if (status.complete) 24.dp else 18.dp),
                )
            }
        }
    }
    if (confirmRemove) {
        AlertDialog(
            onDismissRequest = { confirmRemove = false },
            title = { Text("Remove download?") },
            text = { Text("Songs that are also in another downloaded album or playlist stay on the phone.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmRemove = false
                    onRemove()
                }) { Text("Remove") }
            },
            dismissButton = { TextButton(onClick = { confirmRemove = false }) { Text("Cancel") } },
        )
    }
}

/** A song's download state, for the end of its row; nothing when it isn't downloaded. */
@Composable
fun TrackDownloadIndicator(trackId: String) {
    val states by koinInject<Downloads>().states.collectAsStateWithLifecycle()
    val modifier = Modifier.size(16.dp)
    when (states[trackId]) {
        DownloadState.Done -> Icon(DownloadedIcon, contentDescription = "Downloaded", tint = MaterialTheme.colorScheme.primary, modifier = modifier)
        DownloadState.Downloading -> CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 1.5.dp)
        DownloadState.Queued -> Icon(DownloadIcon, contentDescription = "Waiting to download", tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = modifier)
        DownloadState.Failed -> Icon(Icons.Default.Warning, contentDescription = "Download failed", tint = MaterialTheme.colorScheme.error, modifier = modifier)
        null -> Unit
    }
}

/** Whether the song can be played right now; see [Playability]. */
@Composable
fun isPlayable(trackId: String): Boolean {
    val offlinePlayable by koinInject<Playability>().offlinePlayable.collectAsStateWithLifecycle()
    return offlinePlayable?.contains(trackId) ?: true
}

/** A strip saying the app is offline; nothing while online. */
@Composable
fun OfflineBar() {
    val online by koinInject<Playability>().online.collectAsStateWithLifecycle()
    if (online) return
    Surface(color = MaterialTheme.colorScheme.surfaceVariant) {
        Text(
            "Offline: only downloaded songs can play",
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
        )
    }
}

/** Asked once, after the first download: phones that stop background work would stop downloads too. */
@Composable
fun BackgroundAccessPrompt() {
    val downloads = koinInject<Downloads>()
    val ask by downloads.askForBackground.collectAsStateWithLifecycle()
    if (!ask) return
    val scope = rememberCoroutineScope()
    val done: () -> Unit = { scope.launch { downloads.backgroundPromptDone() } }
    AlertDialog(
        onDismissRequest = done,
        title = { Text("Keep downloads going") },
        text = {
            Column {
                Text(
                    "Your phone may stop downloads while Lira is in the background. Allow Lira to run without battery " +
                        "restrictions. On Xiaomi phones, also turn on Autostart for Lira.",
                )
                TextButton(onClick = { downloads.openAutostartSettings() }) { Text("Autostart settings") }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                downloads.requestUnrestricted()
                done()
            }) { Text("Allow") }
        },
        dismissButton = { TextButton(onClick = done) { Text("Not now") } },
    )
}

/** "340 MB", "1.2 GB". */
fun formatBytes(bytes: Long): String {
    val mb = bytes / (1024.0 * 1024.0)
    return when {
        mb >= 1024 -> "${((mb / 1024) * 10).toLong() / 10.0} GB"
        mb >= 10 -> "${mb.toLong()} MB"
        else -> "${(mb * 10).toLong() / 10.0} MB"
    }
}
