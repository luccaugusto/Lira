package dev.lira.ui.downloads

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.lira.data.db.CollectionKind
import dev.lira.data.db.DownloadCollectionRow
import dev.lira.downloads.DownloadQuality
import dev.lira.ui.components.BackButton
import dev.lira.ui.components.Cover
import dev.lira.ui.components.PlaylistIcon
import dev.lira.ui.components.SectionTitle
import dev.lira.ui.components.formatBytes
import dev.lira.ui.components.songCount
import org.koin.compose.viewmodel.koinViewModel

/** What is downloaded, what is still downloading, the space it takes, and the download settings. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DownloadsScreen(
    onBack: () -> Unit,
    onAlbum: (String) -> Unit,
    onPlaylist: (String) -> Unit,
    viewModel: DownloadsViewModel = koinViewModel(),
) {
    val summary by viewModel.summary.collectAsStateWithLifecycle()
    val collections by viewModel.collections.collectAsStateWithLifecycle()
    val active by viewModel.active.collectAsStateWithLifecycle()
    val quality by viewModel.quality.collectAsStateWithLifecycle()
    val wifiOnly by viewModel.wifiOnly.collectAsStateWithLifecycle()
    val freeBytes by viewModel.freeBytes.collectAsStateWithLifecycle()
    val backgroundRestricted by viewModel.backgroundRestricted.collectAsStateWithLifecycle()
    var confirmRemoveAll by remember { mutableStateOf(false) }

    LifecycleResumeEffect(Unit) {
        viewModel.refresh()
        onPauseOrDispose {}
    }
    LaunchedEffect(summary?.done) { viewModel.refresh() }

    Scaffold(topBar = { TopAppBar(title = { Text("Downloads") }, navigationIcon = { BackButton(onBack) }) }) { padding ->
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(top = padding.calculateTopPadding(), bottom = 24.dp)) {
            item {
                Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    summary?.let { s ->
                        Text("${songCount(s.done)} downloaded · ${formatBytes(s.doneBytes)}", style = MaterialTheme.typography.titleMedium)
                        val waiting = s.queued + s.downloading
                        if (waiting > 0) Text("${songCount(waiting)} waiting to download", style = MaterialTheme.typography.bodyMedium)
                    }
                    freeBytes?.let {
                        Text(
                            "${formatBytes(it)} free on this phone",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
            summary?.failed?.takeIf { it > 0 }?.let { failed ->
                item {
                    ListItem(
                        supportingContent = { Text("They are tried again on their own; retry now to try those that gave up too.") },
                        trailingContent = { TextButton(onClick = viewModel::retryFailed) { Text("Retry") } },
                    ) { Text("${songCount(failed)} failed", color = MaterialTheme.colorScheme.error) }
                }
            }
            if (backgroundRestricted && summary?.let { it.queued + it.downloading + it.done } != 0) {
                item {
                    ListItem(
                        supportingContent = {
                            Text("Your phone may stop downloads while Lira is in the background. On Xiaomi phones, also turn on Autostart.")
                        },
                    ) { Text("Battery restrictions are on") }
                    Column(Modifier.padding(horizontal = 8.dp)) {
                        TextButton(onClick = viewModel::allowBackground) { Text("Allow in the background") }
                        TextButton(onClick = { viewModel.openAutostartSettings() }) { Text("Autostart settings") }
                    }
                }
            }

            if (active.isNotEmpty()) {
                item { SectionTitle("Downloading") }
                items(active, key = { "active-${it.trackId}" }) { download ->
                    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(download.name, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        val total = download.totalBytes
                        if (total != null && total > 0) {
                            LinearProgressIndicator(progress = { download.bytes.toFloat() / total }, modifier = Modifier.fillMaxWidth())
                        } else {
                            LinearProgressIndicator(Modifier.fillMaxWidth())
                        }
                    }
                }
            }

            item { SectionTitle("Downloaded") }
            if (collections.isEmpty()) {
                item {
                    Text(
                        "Download albums, playlists or your favourites from their pages.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 16.dp),
                    )
                }
            }
            items(collections, key = { "${it.kind}-${it.id}" }) { collection ->
                CollectionRow(
                    collection,
                    onOpen = when (collection.kind) {
                        CollectionKind.Album -> ({ onAlbum(collection.id) })
                        CollectionKind.Playlist -> ({ onPlaylist(collection.id) })
                        CollectionKind.Favourites -> null
                    }.takeIf { collection.name != null },
                    onRemove = { viewModel.remove(collection) },
                )
            }

            item { SectionTitle("Quality") }
            item {
                Text(
                    "Applies to songs downloaded from now on. Converted files are smaller and play on every phone.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 16.dp),
                )
            }
            items(DownloadQuality.entries, key = { "quality-${it.name}" }) { option ->
                ListItem(
                    modifier = Modifier.selectable(selected = option == quality, role = Role.RadioButton) { viewModel.setQuality(option) },
                    leadingContent = { RadioButton(selected = option == quality, onClick = null) },
                ) { Text(option.label) }
            }
            item {
                ListItem(
                    supportingContent = { Text("Wait for Wi-Fi instead of using mobile data.") },
                    trailingContent = { Switch(checked = wifiOnly, onCheckedChange = viewModel::setWifiOnly) },
                ) { Text("Download on Wi-Fi only") }
            }
            if (collections.isNotEmpty() || (summary?.done ?: 0) > 0) {
                item {
                    OutlinedButton(onClick = { confirmRemoveAll = true }, modifier = Modifier.padding(16.dp)) { Text("Remove all downloads") }
                }
            }
        }
    }

    if (confirmRemoveAll) {
        AlertDialog(
            onDismissRequest = { confirmRemoveAll = false },
            title = { Text("Remove all downloads?") },
            text = { Text("Every downloaded song is deleted from this phone.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmRemoveAll = false
                    viewModel.removeAll()
                }) { Text("Remove") }
            },
            dismissButton = { TextButton(onClick = { confirmRemoveAll = false }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun CollectionRow(collection: DownloadCollectionRow, onOpen: (() -> Unit)?, onRemove: () -> Unit) {
    var confirm by remember { mutableStateOf(false) }
    val kind = when (collection.kind) {
        CollectionKind.Album -> "Album"
        CollectionKind.Playlist -> "Playlist"
        CollectionKind.Favourites -> "Your favourite songs"
    }
    ListItem(
        onClick = onOpen ?: {},
        enabled = onOpen != null,
        supportingContent = { Text(kind) },
        leadingContent = {
            when (collection.kind) {
                CollectionKind.Favourites -> Icon(Icons.Default.Favorite, contentDescription = null, modifier = Modifier.size(48.dp).padding(12.dp))
                CollectionKind.Album -> Cover(collection.id, collection.imageTag, 48.dp, Modifier.size(48.dp))
                CollectionKind.Playlist -> Cover(collection.id, collection.imageTag, 48.dp, Modifier.size(48.dp), fallback = PlaylistIcon)
            }
        },
        trailingContent = { IconButton(onClick = { confirm = true }) { Icon(Icons.Default.Delete, contentDescription = "Remove download") } },
    ) { Text(DownloadsViewModel.title(collection), maxLines = 1, overflow = TextOverflow.Ellipsis) }

    if (confirm) {
        AlertDialog(
            onDismissRequest = { confirm = false },
            title = { Text("Remove download?") },
            text = { Text("Songs that are also in another downloaded album or playlist stay on the phone.") },
            confirmButton = {
                TextButton(onClick = {
                    confirm = false
                    onRemove()
                }) { Text("Remove") }
            },
            dismissButton = { TextButton(onClick = { confirm = false }) { Text("Cancel") } },
        )
    }
}
