package dev.lira.ui.detail

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.paging.compose.collectAsLazyPagingItems
import androidx.paging.compose.itemKey
import dev.lira.downloads.CollectionStatus
import dev.lira.ui.components.AlbumCard
import dev.lira.ui.components.BackScaffold
import dev.lira.ui.components.Cover
import dev.lira.ui.components.DownloadToggle
import dev.lira.ui.components.MusicNote
import dev.lira.ui.components.PlaylistIcon
import dev.lira.ui.components.SectionTitle
import dev.lira.ui.components.ShuffleIcon
import dev.lira.ui.components.TrackRow
import dev.lira.ui.components.formatLength
import dev.lira.ui.components.songCount
import org.koin.compose.viewmodel.koinViewModel
import org.koin.core.parameter.parametersOf

@Composable
private fun Header(
    itemId: String,
    imageTag: String?,
    title: String,
    shape: Shape = RoundedCornerShape(8.dp),
    fallback: ImageVector = MusicNote,
    subtitle: @Composable () -> Unit = {},
) {
    Column(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 8.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Cover(itemId, imageTag, 220.dp, Modifier.size(220.dp), shape, fallback)
        Spacer(Modifier.height(4.dp))
        Text(title, style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
        subtitle()
    }
}

@Composable
private fun PlayButton(onClick: () -> Unit) {
    Button(onClick = onClick) {
        Icon(Icons.Default.PlayArrow, contentDescription = null, modifier = Modifier.size(ButtonDefaults.IconSize))
        Spacer(Modifier.width(ButtonDefaults.IconSpacing))
        Text("Play")
    }
}

/** Play and shuffle, plus a download toggle when [onDownload] is given. */
@Composable
private fun Actions(
    onPlay: () -> Unit,
    onShuffle: () -> Unit,
    status: CollectionStatus? = null,
    onDownload: ((Boolean) -> Unit)? = null,
) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        PlayButton(onPlay)
        FilledTonalIconButton(onClick = onShuffle) { Icon(ShuffleIcon, contentDescription = "Shuffle") }
        if (onDownload != null) DownloadToggle(status, onDownload = { onDownload(true) }, onRemove = { onDownload(false) })
    }
}

@Composable
private fun Details(text: String) {
    Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
fun AlbumScreen(id: String, onBack: () -> Unit, onArtist: (String) -> Unit, onAddToPlaylist: (String) -> Unit) {
    val viewModel = koinViewModel<AlbumViewModel>(key = "album-$id") { parametersOf(id) }
    val album by viewModel.album.collectAsStateWithLifecycle()
    val artists by viewModel.artists.collectAsStateWithLifecycle()
    val tracks by viewModel.tracks.collectAsStateWithLifecycle()
    val download by viewModel.download.collectAsStateWithLifecycle()
    val trackStatus by viewModel.trackStatus.collectAsStateWithLifecycle()

    BackScaffold(onBack = onBack) { padding ->
        val current = album ?: return@BackScaffold
        val multiDisc = tracks.mapNotNull { it.discNumber }.distinct().size > 1
        LazyColumn(Modifier.fillMaxSize(), contentPadding = padding) {
            item {
                Header(current.id, current.imageTag, current.name) {
                    val artist = artists.firstOrNull()
                    Text(
                        current.artistName,
                        style = MaterialTheme.typography.titleMedium,
                        color = MaterialTheme.colorScheme.primary,
                        modifier = if (artist != null) Modifier.clickable { onArtist(artist.id) } else Modifier,
                    )
                    val length = tracks.sumOf { it.durationMs ?: 0 }
                    Details(
                        listOfNotNull(current.year?.toString(), songCount(tracks.size), formatLength(length).takeIf { length > 0 })
                            .joinToString(" · "),
                    )
                    if (tracks.isNotEmpty()) Actions({ viewModel.play(null) }, viewModel::shuffle, download, viewModel::download)
                }
            }
            itemsIndexed(tracks, key = { _, track -> track.id }) { index, track ->
                if (multiDisc && track.discNumber != tracks.getOrNull(index - 1)?.discNumber) {
                    SectionTitle("Disc ${track.discNumber ?: "?"}")
                }
                TrackRow(
                    track,
                    trackStatus.playable(track.id),
                    trackStatus.state(track.id),
                    onClick = { viewModel.play(index) },
                    number = track.trackNumber ?: (index + 1),
                    showArtist = track.artistNames != current.artistName,
                    onAddToQueue = { viewModel.addToQueue(track) },
                    onAddToPlaylist = { onAddToPlaylist(track.id) },
                )
            }
        }
    }
}

@Composable
fun ArtistScreen(id: String, onBack: () -> Unit, onAlbum: (String) -> Unit) {
    val viewModel = koinViewModel<ArtistViewModel>(key = "artist-$id") { parametersOf(id) }
    val artist by viewModel.artist.collectAsStateWithLifecycle()
    val albums by viewModel.albums.collectAsStateWithLifecycle()

    BackScaffold(onBack = onBack) { padding ->
        val current = artist ?: return@BackScaffold
        LazyVerticalGrid(
            columns = GridCells.Adaptive(150.dp),
            contentPadding = PaddingValues(
                start = 8.dp,
                end = 8.dp,
                top = padding.calculateTopPadding(),
                bottom = padding.calculateBottomPadding() + 8.dp,
            ),
            modifier = Modifier.fillMaxSize(),
        ) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                Header(current.id, current.imageTag, current.name, CircleShape, Icons.Default.Person) {
                    Details(if (albums.size == 1) "1 album" else "${albums.size} albums")
                    if (albums.isNotEmpty()) Actions(viewModel::play, viewModel::shuffle)
                }
            }
            items(albums, key = { it.id }) { AlbumCard(it, { onAlbum(it.id) }) }
        }
    }
}

@Composable
fun PlaylistScreen(id: String, onBack: () -> Unit, onAddToPlaylist: (String) -> Unit) {
    val viewModel = koinViewModel<PlaylistViewModel>(key = "playlist-$id") { parametersOf(id) }
    val playlist by viewModel.playlist.collectAsStateWithLifecycle()
    val trackStatus by viewModel.trackStatus.collectAsStateWithLifecycle()
    val tracks = viewModel.tracks.collectAsLazyPagingItems()
    val download by viewModel.download.collectAsStateWithLifecycle()

    BackScaffold(onBack = onBack) { padding ->
        val current = playlist ?: return@BackScaffold
        LazyColumn(Modifier.fillMaxSize(), contentPadding = padding) {
            item {
                Header(current.id, current.imageTag, current.name, fallback = PlaylistIcon) {
                    Details(
                        listOfNotNull(songCount(current.trackCount), current.durationMs?.takeIf { it > 0 }?.let(::formatLength))
                            .joinToString(" · "),
                    )
                    if (current.trackCount > 0) Actions({ viewModel.play(null) }, viewModel::shuffle, download, viewModel::download)
                }
            }
            items(count = tracks.itemCount, key = tracks.itemKey { it.position }) { index ->
                val row = tracks[index]
                if (row != null) {
                    TrackRow(row.track, trackStatus.playable(row.track.id), trackStatus.state(row.track.id), onClick = { viewModel.play(index) }, onAddToQueue = { viewModel.addToQueue(row.track) }, onAddToPlaylist = { onAddToPlaylist(row.track.id) })
                } else {
                    Spacer(Modifier.height(72.dp))
                }
            }
        }
    }
}
