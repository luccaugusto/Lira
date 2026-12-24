package dev.lira.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Person
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import coil3.compose.AsyncImage
import dev.lira.data.db.AlbumEntity
import dev.lira.data.db.ArtistEntity
import dev.lira.data.db.PlaylistRow
import dev.lira.data.db.DownloadState
import dev.lira.data.db.TrackEntity
import dev.lira.data.jellyfin.Artwork
import org.koin.compose.koinInject

private val CoverShape = RoundedCornerShape(6.dp)

/** Cover art, or [fallback] on a plain tile when there is none or it can't be loaded. */
@Composable
fun Cover(
    itemId: String?,
    tag: String?,
    size: Dp,
    modifier: Modifier = Modifier,
    shape: Shape = CoverShape,
    fallback: ImageVector = MusicNote,
) {
    val artwork = koinInject<Artwork>()
    val sizePx = with(LocalDensity.current) { size.roundToPx() }
    val url = remember(itemId, tag, sizePx) { artwork.url(itemId, tag, sizePx) }
    Box(
        modifier = modifier.clip(shape).background(MaterialTheme.colorScheme.surfaceVariant),
        contentAlignment = Alignment.Center,
    ) {
        Icon(fallback, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        if (url != null) {
            AsyncImage(
                model = url,
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize(),
            )
        }
    }
}

@Composable
fun AlbumCard(album: AlbumEntity, onClick: () -> Unit, modifier: Modifier = Modifier) {
    CoverCard(
        title = album.name,
        subtitle = album.artistName,
        onClick = onClick,
        modifier = modifier,
    ) { Cover(album.id, album.imageTag, 160.dp, Modifier.fillMaxSize()) }
}

@Composable
fun PlaylistCard(playlist: PlaylistRow, onClick: () -> Unit, modifier: Modifier = Modifier) {
    CoverCard(
        title = playlist.name,
        subtitle = songCount(playlist.trackCount),
        onClick = onClick,
        modifier = modifier,
    ) { Cover(playlist.id, playlist.imageTag, 160.dp, Modifier.fillMaxSize(), fallback = PlaylistIcon) }
}

@Composable
private fun CoverCard(
    title: String,
    subtitle: String,
    onClick: () -> Unit,
    modifier: Modifier,
    cover: @Composable () -> Unit,
) {
    Column(
        modifier = modifier.clip(CoverShape).clickable(onClick = onClick).padding(4.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Box(Modifier.fillMaxWidth().aspectRatio(1f)) { cover() }
        Text(title, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(
            subtitle,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** Fixed-width card for horizontal rows. */
val CardWidth = 140.dp

@Composable
fun ArtistRow(artist: ArtistEntity, onClick: () -> Unit) {
    ListItem(
        onClick = onClick,
        leadingContent = { Cover(artist.id, artist.imageTag, 48.dp, Modifier.size(48.dp), CircleShape, Icons.Default.Person) },
    ) { Text(artist.name, maxLines = 1, overflow = TextOverflow.Ellipsis) }
}

@Composable
fun AlbumRow(album: AlbumEntity, onClick: () -> Unit) {
    ListItem(
        onClick = onClick,
        supportingContent = {
            Text(listOfNotNull(album.artistName.ifEmpty { null }, album.year?.toString()).joinToString(" · "), maxLines = 1)
        },
        leadingContent = { Cover(album.id, album.imageTag, 56.dp, Modifier.size(56.dp)) },
    ) { Text(album.name, maxLines = 1, overflow = TextOverflow.Ellipsis) }
}

@Composable
fun PlaylistListRow(playlist: PlaylistRow, onClick: () -> Unit) {
    ListItem(
        onClick = onClick,
        supportingContent = { Text(songCount(playlist.trackCount)) },
        leadingContent = { Cover(playlist.id, playlist.imageTag, 56.dp, Modifier.size(56.dp), fallback = PlaylistIcon) },
    ) { Text(playlist.name, maxLines = 1, overflow = TextOverflow.Ellipsis) }
}

/**
 * A song with its cover; [number] replaces the cover, as on an album's own page.
 * Greyed out and inert while it can't be played, i.e. offline and not downloaded.
 */
@Composable
fun TrackRow(
    track: TrackEntity,
    playable: Boolean,
    downloadState: DownloadState?,
    onClick: () -> Unit,
    number: Int? = null,
    showArtist: Boolean = true,
    onAddToQueue: (() -> Unit)? = null,
    onAddToPlaylist: (() -> Unit)? = null,
) {
    ListItem(
        onClick = onClick,
        enabled = playable,
        supportingContent = if (showArtist) {
            { Text(track.artistNames, maxLines = 1, overflow = TextOverflow.Ellipsis) }
        } else {
            null
        },
        leadingContent = {
            if (number != null) {
                Text(
                    number.toString(),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.width(28.dp),
                )
            } else {
                Cover(track.imageItemId, track.imageTag, 48.dp, Modifier.size(48.dp).alpha(if (playable) 1f else DisabledAlpha))
            }
        },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                TrackDownloadIndicator(downloadState)
                if (track.isFavorite) {
                    Icon(
                        Icons.Default.Favorite,
                        contentDescription = "Favourite",
                        tint = MaterialTheme.colorScheme.primary.copy(alpha = if (playable) 1f else DisabledAlpha),
                        modifier = Modifier.size(16.dp),
                    )
                }
                track.durationMs?.let { Text(formatDuration(it), style = MaterialTheme.typography.bodySmall) }
                if (onAddToQueue != null || onAddToPlaylist != null) TrackMenu(onAddToQueue, onAddToPlaylist, enabled = playable)
            }
        },
    ) { Text(track.name, maxLines = 1, overflow = TextOverflow.Ellipsis) }
}

private const val DisabledAlpha = 0.38f

@Composable
private fun TrackMenu(onAddToQueue: (() -> Unit)?, onAddToPlaylist: (() -> Unit)?, enabled: Boolean) {
    var open by remember { mutableStateOf(false) }
    @Composable
    fun Item(label: String, action: (() -> Unit)?) {
        if (action == null) return
        DropdownMenuItem(
            text = { Text(label) },
            onClick = {
                open = false
                action()
            },
        )
    }
    Box {
        IconButton(onClick = { open = true }, enabled = enabled) { Icon(Icons.Default.MoreVert, contentDescription = "More") }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            Item("Add to queue", onAddToQueue)
            Item("Add to playlist", onAddToPlaylist)
        }
    }
}

@Composable
fun SectionTitle(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.titleMedium,
        fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
    )
}

fun songCount(count: Int) = if (count == 1) "1 song" else "$count songs"

fun formatDuration(ms: Long): String {
    val totalSeconds = ms / 1000
    val hours = totalSeconds / 3600
    val minutes = (totalSeconds % 3600) / 60
    val seconds = totalSeconds % 60
    return if (hours > 0) {
        "$hours:${minutes.toString().padStart(2, '0')}:${seconds.toString().padStart(2, '0')}"
    } else {
        "$minutes:${seconds.toString().padStart(2, '0')}"
    }
}

/** Total length for headers, e.g. "1 h 12 min". */
fun formatLength(ms: Long): String {
    val minutes = (ms + 30_000) / 60_000
    return if (minutes >= 60) "${minutes / 60} h ${minutes % 60} min" else "$minutes min"
}
