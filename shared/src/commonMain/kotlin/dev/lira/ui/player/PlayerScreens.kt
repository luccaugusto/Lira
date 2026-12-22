package dev.lira.ui.player

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.lira.playback.PlaybackState
import dev.lira.playback.RepeatMode
import dev.lira.ui.components.Cover
import dev.lira.ui.components.EmptyMessage
import dev.lira.ui.components.PauseIcon
import dev.lira.ui.components.PlaylistIcon
import dev.lira.ui.components.RepeatIcon
import dev.lira.ui.components.RepeatOneIcon
import dev.lira.ui.components.ShuffleIcon
import dev.lira.ui.components.SkipNextIcon
import dev.lira.ui.components.SkipPreviousIcon
import dev.lira.ui.components.formatDuration
import org.koin.compose.viewmodel.koinViewModel

/** The bar above the bottom navigation while something is loaded; tapping it opens the full player. */
@Composable
fun MiniPlayer(onOpen: () -> Unit, viewModel: PlayerViewModel = koinViewModel()) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val current = state.current ?: return

    Surface(tonalElevation = 3.dp, modifier = Modifier.fillMaxWidth().clickable(onClick = onOpen)) {
        Column {
            Row(
                modifier = Modifier.padding(start = 8.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Cover(current.imageItemId, current.imageTag, 44.dp, Modifier.size(44.dp))
                Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                    Text(current.title, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        state.error ?: current.artist,
                        style = MaterialTheme.typography.bodySmall,
                        color = if (state.error != null) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                IconButton(onClick = viewModel::togglePlayPause) { PlayPauseIcon(state) }
                IconButton(onClick = viewModel::next, enabled = state.hasNext) { Icon(SkipNextIcon, contentDescription = "Next") }
            }
            LinearProgressIndicator(
                progress = { state.progress },
                modifier = Modifier.fillMaxWidth().height(2.dp),
                drawStopIndicator = {},
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NowPlayingScreen(
    onClose: () -> Unit,
    onAlbum: (String) -> Unit,
    onQueue: () -> Unit,
    viewModel: PlayerViewModel = koinViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()

    Scaffold(
        topBar = {
            TopAppBar(
                title = {},
                navigationIcon = {
                    IconButton(onClick = onClose) { Icon(Icons.Default.KeyboardArrowDown, contentDescription = "Close") }
                },
                actions = {
                    if (state.current != null) IconButton(onClick = onQueue) { Icon(PlaylistIcon, contentDescription = "Queue") }
                },
            )
        },
    ) { padding ->
        val current = state.current
        if (current == null) {
            EmptyMessage("Nothing is playing.", Modifier.padding(padding))
            return@Scaffold
        }
        Column(
            modifier = Modifier.fillMaxSize().padding(padding).padding(horizontal = 24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Cover(
                current.imageItemId,
                current.imageTag,
                400.dp,
                Modifier.fillMaxWidth().aspectRatio(1f),
                RoundedCornerShape(12.dp),
            )
            Spacer(Modifier.height(16.dp))
            Text(
                current.title,
                style = MaterialTheme.typography.headlineSmall,
                textAlign = TextAlign.Center,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                current.artist,
                style = MaterialTheme.typography.titleMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (current.album != null) {
                Text(
                    current.album,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.primary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = current.albumId?.let { id -> Modifier.clickable { onAlbum(id) } } ?: Modifier,
                )
            }
            Spacer(Modifier.height(8.dp))
            SeekBar(state, viewModel::seekTo)
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                IconToggleButton(checked = state.shuffle, onCheckedChange = { viewModel.toggleShuffle() }) {
                    Icon(ShuffleIcon, contentDescription = if (state.shuffle) "Shuffle on" else "Shuffle off")
                }
                IconButton(onClick = viewModel::previous, modifier = Modifier.size(56.dp)) {
                    Icon(SkipPreviousIcon, contentDescription = "Previous", modifier = Modifier.size(36.dp))
                }
                FilledIconButton(onClick = viewModel::togglePlayPause, modifier = Modifier.size(72.dp)) {
                    PlayPauseIcon(state, Modifier.size(40.dp))
                }
                IconButton(onClick = viewModel::next, enabled = state.hasNext, modifier = Modifier.size(56.dp)) {
                    Icon(SkipNextIcon, contentDescription = "Next", modifier = Modifier.size(36.dp))
                }
                IconToggleButton(checked = state.repeat != RepeatMode.Off, onCheckedChange = { viewModel.cycleRepeat() }) {
                    when (state.repeat) {
                        RepeatMode.Off -> Icon(RepeatIcon, contentDescription = "Repeat off")
                        RepeatMode.All -> Icon(RepeatIcon, contentDescription = "Repeat all")
                        RepeatMode.One -> Icon(RepeatOneIcon, contentDescription = "Repeat one")
                    }
                }
            }
            state.error?.let {
                Text(it, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error, textAlign = TextAlign.Center)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SeekBar(state: PlaybackState, onSeek: (Long) -> Unit) {
    val duration = state.durationMs.coerceAtLeast(0)
    val slider = remember(duration) { SliderState(0f, 0, 0f..duration.coerceAtLeast(1).toFloat()) }
    var seeking by remember { mutableStateOf(false) }
    LaunchedEffect(slider, state.positionMs) {
        if (!seeking) slider.value = state.positionMs.coerceIn(0, duration).toFloat()
    }

    Column(Modifier.fillMaxWidth()) {
        Slider(
            state = slider,
            enabled = duration > 0,
            onValueChange = {
                seeking = true
                slider.value = it
            },
            onValueChangeFinished = {
                onSeek(slider.value.toLong())
                seeking = false
            },
        )
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            val style = MaterialTheme.typography.bodySmall
            Text(formatDuration(slider.value.toLong()), style = style, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(formatDuration(duration), style = style, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun PlayPauseIcon(state: PlaybackState, modifier: Modifier = Modifier) {
    if (state.isPlaying) {
        Icon(PauseIcon, contentDescription = "Pause", modifier = modifier)
    } else {
        Icon(Icons.Default.PlayArrow, contentDescription = "Play", modifier = modifier)
    }
}

private val PlaybackState.progress: Float
    get() = if (durationMs > 0) (positionMs.toFloat() / durationMs).coerceIn(0f, 1f) else 0f
