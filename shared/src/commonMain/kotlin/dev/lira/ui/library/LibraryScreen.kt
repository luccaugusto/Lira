package dev.lira.ui.library

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.paging.LoadState
import androidx.paging.compose.LazyPagingItems
import androidx.paging.compose.collectAsLazyPagingItems
import androidx.paging.compose.itemKey
import dev.lira.data.db.AlbumEntity
import dev.lira.downloads.CollectionStatus
import dev.lira.sync.SyncStatus
import dev.lira.ui.components.AlbumCard
import dev.lira.ui.components.ArtistRow
import dev.lira.ui.components.DownloadToggle
import dev.lira.ui.components.songCount
import dev.lira.ui.components.EmptyMessage
import dev.lira.ui.components.PlaylistListRow
import dev.lira.ui.components.SearchButton
import dev.lira.ui.components.TrackRow
import dev.lira.ui.playlists.NewPlaylistDialog
import dev.lira.ui.playlists.NewPlaylistRow
import dev.lira.ui.playlists.PlaylistEdit
import org.koin.compose.viewmodel.koinViewModel

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LibraryScreen(
    onAlbum: (String) -> Unit,
    onArtist: (String) -> Unit,
    onPlaylist: (String) -> Unit,
    onSearch: () -> Unit,
    onAddToPlaylist: (String) -> Unit,
    viewModel: LibraryViewModel = koinViewModel(),
) {
    val tab by viewModel.tab.collectAsStateWithLifecycle()
    val syncStatus by viewModel.syncStatus.collectAsStateWithLifecycle()
    val favouritesDownload by viewModel.favouritesDownload.collectAsStateWithLifecycle()
    val downloadedOnly by viewModel.downloadedOnly.collectAsStateWithLifecycle()
    val trackStatus by viewModel.trackStatus.collectAsStateWithLifecycle()
    val newPlaylist by viewModel.newPlaylist.collectAsStateWithLifecycle()
    var naming by remember { mutableStateOf(false) }

    LaunchedEffect(newPlaylist) {
        val created = newPlaylist as? PlaylistEdit.Done ?: return@LaunchedEffect
        naming = false
        viewModel.resetNewPlaylist()
        onPlaylist(created.playlistId)
    }

    if (naming) {
        NewPlaylistDialog(newPlaylist, onCreate = viewModel::createPlaylist, onDismiss = { naming = false })
    }

    Scaffold(topBar = { TopAppBar(title = { Text("Library") }, actions = { SearchButton(onSearch) }) }) { padding ->
        Column(Modifier.fillMaxSize().padding(padding)) {
            PrimaryScrollableTabRow(selectedTabIndex = tab.ordinal, edgePadding = 8.dp) {
                LibraryTab.entries.forEach {
                    Tab(selected = it == tab, onClick = { viewModel.selectTab(it) }, text = { Text(it.title) })
                }
            }
            FilterChip(
                selected = downloadedOnly,
                onClick = { viewModel.setDownloadedOnly(!downloadedOnly) },
                label = { Text("Downloaded") },
                leadingIcon = if (downloadedOnly) {
                    { Icon(Icons.Default.Check, contentDescription = null, modifier = Modifier.size(FilterChipDefaults.IconSize)) }
                } else {
                    null
                },
                modifier = Modifier.padding(horizontal = 16.dp),
            )
            PullToRefreshBox(
                isRefreshing = syncStatus is SyncStatus.Running,
                onRefresh = viewModel::refresh,
                modifier = Modifier.fillMaxSize(),
            ) {
                val emptyText = if (downloadedOnly) tab.emptyDownloadedText else tab.emptyText
                when (tab) {
                    LibraryTab.Playlists -> PagedList(
                        viewModel.playlists.collectAsLazyPagingItems(),
                        { it.id },
                        emptyText,
                        header = if (downloadedOnly) {
                            null
                        } else {
                            {
                                NewPlaylistRow(onClick = {
                                    viewModel.resetNewPlaylist()
                                    naming = true
                                })
                            }
                        },
                    ) { _, playlist ->
                        PlaylistListRow(playlist) { onPlaylist(playlist.id) }
                    }
                    LibraryTab.Albums -> AlbumGrid(
                        viewModel.albums.collectAsLazyPagingItems(),
                        emptyText,
                        onAlbum,
                    )
                    LibraryTab.Artists -> PagedList(
                        viewModel.artists.collectAsLazyPagingItems(),
                        { it.id },
                        emptyText,
                    ) { _, artist ->
                        ArtistRow(artist) { onArtist(artist.id) }
                    }
                    LibraryTab.Songs -> PagedList(
                        viewModel.songs.collectAsLazyPagingItems(),
                        { it.id },
                        emptyText,
                    ) { index, track ->
                        TrackRow(track, trackStatus.playable(track.id), trackStatus.state(track.id), onClick = { viewModel.playSongs(index, favoritesOnly = false) }, onAddToQueue = { viewModel.addToQueue(track) }, onAddToPlaylist = { onAddToPlaylist(track.id) })
                    }
                    LibraryTab.Favourites -> PagedList(
                        viewModel.favouriteSongs.collectAsLazyPagingItems(),
                        { it.id },
                        emptyText,
                        header = { FavouritesDownload(favouritesDownload, viewModel::downloadFavourites) },
                    ) { index, track ->
                        TrackRow(track, trackStatus.playable(track.id), trackStatus.state(track.id), onClick = { viewModel.playSongs(index, favoritesOnly = true) }, onAddToQueue = { viewModel.addToQueue(track) }, onAddToPlaylist = { onAddToPlaylist(track.id) })
                    }
                }
            }
        }
    }
}

@Composable
private fun <T : Any> PagedList(
    items: LazyPagingItems<T>,
    key: (T) -> String,
    emptyText: String,
    header: (@Composable () -> Unit)? = null,
    row: @Composable (index: Int, item: T) -> Unit,
) {
    if (items.isLoaded && items.itemCount == 0) {
        EmptyMessage(emptyText)
        return
    }
    LazyColumn(Modifier.fillMaxSize(), state = rememberLazyListState(), contentPadding = PaddingValues(bottom = 16.dp)) {
        if (header != null) item(key = "header") { header() }
        items(count = items.itemCount, key = items.itemKey(key)) { index ->
            val item = items[index]
            if (item != null) row(index, item) else Spacer(Modifier.height(72.dp))
        }
    }
}

@Composable
private fun FavouritesDownload(status: CollectionStatus?, onDownload: (Boolean) -> Unit) {
    ListItem(
        supportingContent = status?.takeIf { it.downloaded }?.let { { Text("${it.done} of ${songCount(it.total)} downloaded") } },
        trailingContent = { DownloadToggle(status, onDownload = { onDownload(true) }, onRemove = { onDownload(false) }) },
    ) { Text(if (status?.downloaded == true) "Favourites are downloaded" else "Download your favourites") }
}

@Composable
private fun AlbumGrid(items: LazyPagingItems<AlbumEntity>, emptyText: String, onAlbum: (String) -> Unit) {
    if (items.isLoaded && items.itemCount == 0) {
        EmptyMessage(emptyText)
        return
    }
    LazyVerticalGrid(
        columns = GridCells.Adaptive(150.dp),
        state = rememberLazyGridState(),
        contentPadding = PaddingValues(8.dp),
        modifier = Modifier.fillMaxSize(),
    ) {
        items(count = items.itemCount, key = items.itemKey { it.id }) { index ->
            val album = items[index]
            if (album != null) AlbumCard(album, { onAlbum(album.id) }) else Spacer(Modifier.height(200.dp))
        }
    }
}

private val LazyPagingItems<*>.isLoaded: Boolean
    get() = loadState.refresh is LoadState.NotLoading
