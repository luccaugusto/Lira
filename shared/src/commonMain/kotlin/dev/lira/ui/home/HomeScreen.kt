package dev.lira.ui.home

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AccountCircle
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.lira.data.db.AlbumEntity
import dev.lira.sync.SyncStatus
import dev.lira.ui.components.AlbumCard
import dev.lira.ui.components.CardWidth
import dev.lira.ui.components.EmptyMessage
import dev.lira.ui.components.FirstSyncProgress
import dev.lira.ui.components.PlaylistCard
import dev.lira.ui.components.SearchButton
import dev.lira.ui.components.SectionTitle
import org.koin.compose.viewmodel.koinViewModel

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomeScreen(
    onAlbum: (String) -> Unit,
    onPlaylist: (String) -> Unit,
    onSearch: () -> Unit,
    onAccount: () -> Unit,
    viewModel: HomeViewModel = koinViewModel(),
) {
    val syncStatus by viewModel.syncStatus.collectAsStateWithLifecycle()
    val counts by viewModel.counts.collectAsStateWithLifecycle()
    val recent by viewModel.recentAlbums.collectAsStateWithLifecycle()
    val playlists by viewModel.playlists.collectAsStateWithLifecycle()
    val favorites by viewModel.favoriteAlbums.collectAsStateWithLifecycle()

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Lira") },
                actions = {
                    SearchButton(onSearch)
                    IconButton(onClick = onAccount) { Icon(Icons.Default.AccountCircle, contentDescription = "Account") }
                },
            )
        },
    ) { padding ->
        val status = syncStatus
        PullToRefreshBox(
            isRefreshing = status is SyncStatus.Running && !status.firstSync,
            onRefresh = viewModel::refresh,
            modifier = Modifier.fillMaxSize().padding(padding),
        ) {
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 16.dp)) {
                if (status is SyncStatus.Running && status.firstSync) {
                    item { FirstSyncProgress(status) }
                }
                if (status is SyncStatus.Failed) {
                    item {
                        Text(
                            "Couldn't sync. Showing the library saved on this phone.",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                        )
                    }
                }
                val libraryEmpty = counts?.let { it.albums == 0 && it.playlists == 0 } == true
                if (libraryEmpty && status !is SyncStatus.Running) {
                    item { EmptyMessage("Your library is empty. Pull down to sync it with the server.") }
                }

                cardSection("Recently added", recent, { it.id }) { album, modifier -> AlbumCard(album, { onAlbum(album.id) }, modifier) }
                cardSection("Playlists", playlists, { it.id }) { playlist, modifier -> PlaylistCard(playlist, { onPlaylist(playlist.id) }, modifier) }
                favoritesGrid(favorites, onAlbum)
            }
        }
    }
}

/** Favourite albums two to a row, scrolling with the page; nothing when there are none. */
private fun LazyListScope.favoritesGrid(albums: List<AlbumEntity>, onAlbum: (String) -> Unit) {
    if (albums.isEmpty()) return
    item { SectionTitle("Favourite albums") }
    items(albums.chunked(2), key = { "favorite-${it.first().id}" }) { pair ->
        Row(Modifier.padding(horizontal = 12.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            pair.forEach { album -> AlbumCard(album, { onAlbum(album.id) }, Modifier.weight(1f)) }
            if (pair.size == 1) Spacer(Modifier.weight(1f))
        }
    }
}

/** A titled row of cards that scrolls sideways; nothing when [entries] is empty. */
private fun <T> LazyListScope.cardSection(
    title: String,
    entries: List<T>,
    key: (T) -> Any,
    card: @Composable (T, Modifier) -> Unit,
) {
    if (entries.isEmpty()) return
    item { SectionTitle(title) }
    item {
        LazyRow(contentPadding = PaddingValues(horizontal = 12.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            items(entries, key = key) { card(it, Modifier.width(CardWidth)) }
        }
    }
}
