package dev.lira.ui.player

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.lira.data.db.TrackEntity
import dev.lira.playback.PlayQueue
import dev.lira.playback.PlaybackController
import dev.lira.playback.QueueEntry
import dev.lira.playback.QueueManager
import dev.lira.ui.components.BackButton
import dev.lira.ui.components.Cover
import dev.lira.ui.components.DragHandleIcon
import dev.lira.ui.components.EmptyMessage
import dev.lira.ui.components.SectionTitle
import kotlinx.coroutines.flow.StateFlow
import org.koin.compose.viewmodel.koinViewModel
import sh.calvin.reorderable.ReorderableCollectionItemScope
import sh.calvin.reorderable.ReorderableItem
import sh.calvin.reorderable.rememberReorderableLazyListState

class QueueViewModel(private val queueManager: QueueManager, private val playback: PlaybackController) : ViewModel() {
    val queue: StateFlow<PlayQueue<TrackEntity>> = queueManager.queue

    fun skipTo(uid: Long) = playback.skipTo(uid)
    fun remove(uid: Long) = queueManager.remove(uid)
    fun moveAdded(from: Int, to: Int) = queueManager.moveAdded(from, to)
    fun moveUpcoming(from: Int, to: Int) = queueManager.moveUpcoming(from, to)
}

private typealias Entry = QueueEntry<TrackEntity>

/**
 * The current song, then "Next in queue" (added songs) and "Next from" (the rest of the source). Songs are
 * dragged within their part to reorder and swiped away to remove; tapping one plays it.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun QueueScreen(onBack: () -> Unit, viewModel: QueueViewModel = koinViewModel()) {
    val queue by viewModel.queue.collectAsStateWithLifecycle()

    // A drag reorders these copies and is saved to the queue once, when it ends.
    var added by remember { mutableStateOf(queue.added) }
    var upcoming by remember { mutableStateOf(queue.upcoming) }
    var dragging by remember { mutableStateOf(false) }
    LaunchedEffect(queue, dragging) {
        if (!dragging) {
            added = queue.added
            upcoming = queue.upcoming
        }
    }

    val listState = rememberLazyListState()
    val reorderState = rememberReorderableLazyListState(listState) { from, to ->
        val inAdded = added.any { it.uid == from.key }
        val list = if (inAdded) added else upcoming
        val fromIndex = list.indexOfFirst { it.uid == from.key }
        val toIndex = list.indexOfFirst { it.uid == to.key }
        if (fromIndex < 0 || toIndex < 0) return@rememberReorderableLazyListState
        val moved = list.toMutableList().apply { add(toIndex, removeAt(fromIndex)) }
        if (inAdded) added = moved else upcoming = moved
    }

    fun onDragStopped(uid: Long) {
        dragging = false
        val inAdded = added.any { it.uid == uid }
        val before = if (inAdded) queue.added else queue.upcoming
        val after = if (inAdded) added else upcoming
        val from = before.indexOfFirst { it.uid == uid }
        val to = after.indexOfFirst { it.uid == uid }
        if (from < 0 || to < 0 || from == to) return
        if (inAdded) viewModel.moveAdded(from, to) else viewModel.moveUpcoming(from, to)
    }

    Scaffold(topBar = { TopAppBar(title = { Text("Queue") }, navigationIcon = { BackButton(onBack) }) }) { padding ->
        val current = queue.current
        if (current == null) {
            EmptyMessage("Nothing is playing.", Modifier.padding(padding))
            return@Scaffold
        }
        LazyColumn(state = listState, contentPadding = padding, modifier = Modifier.fillMaxSize()) {
            item(key = "now") { SectionTitle("Now playing") }
            item(key = current.uid) { QueueRow(current, onClick = {}) }

            if (added.isNotEmpty()) item(key = "added") { SectionTitle("Next in queue") }
            items(added, key = { it.uid }) { entry ->
                ReorderableItem(reorderState, key = entry.uid) {
                    DismissibleQueueRow(entry, viewModel, onDragStarted = { dragging = true }, onDragStopped = ::onDragStopped)
                }
            }

            if (upcoming.isNotEmpty()) item(key = "upcoming") { SectionTitle("Next from: ${queue.sourceName.orEmpty()}") }
            items(upcoming, key = { it.uid }) { entry ->
                ReorderableItem(reorderState, key = entry.uid) {
                    DismissibleQueueRow(entry, viewModel, onDragStarted = { dragging = true }, onDragStopped = ::onDragStopped)
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ReorderableCollectionItemScope.DismissibleQueueRow(
    entry: Entry,
    viewModel: QueueViewModel,
    onDragStarted: () -> Unit,
    onDragStopped: (Long) -> Unit,
) {
    val dismissState = rememberSwipeToDismissBoxState()
    LaunchedEffect(dismissState.currentValue) {
        if (dismissState.currentValue != SwipeToDismissBoxValue.Settled) viewModel.remove(entry.uid)
    }
    SwipeToDismissBox(
        state = dismissState,
        backgroundContent = {
            Box(
                Modifier.fillMaxSize().background(MaterialTheme.colorScheme.errorContainer).padding(horizontal = 24.dp),
                contentAlignment = if (dismissState.dismissDirection == SwipeToDismissBoxValue.EndToStart) Alignment.CenterEnd else Alignment.CenterStart,
            ) {
                Icon(Icons.Default.Delete, contentDescription = "Remove", tint = MaterialTheme.colorScheme.onErrorContainer)
            }
        },
    ) {
        QueueRow(entry, onClick = { viewModel.skipTo(entry.uid) }) {
            IconButton(
                onClick = {},
                modifier = Modifier.draggableHandle(
                    onDragStarted = { onDragStarted() },
                    onDragStopped = { onDragStopped(entry.uid) },
                ),
            ) {
                Icon(DragHandleIcon, contentDescription = "Reorder")
            }
        }
    }
}

@Composable
private fun QueueRow(entry: Entry, onClick: () -> Unit, trailing: (@Composable () -> Unit)? = null) {
    val track = entry.item
    ListItem(
        onClick = onClick,
        leadingContent = { Cover(track.imageItemId, track.imageTag, 48.dp, Modifier.size(48.dp)) },
        supportingContent = { Text(track.artistNames, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        trailingContent = trailing,
    ) { Text(track.name, maxLines = 1, overflow = TextOverflow.Ellipsis) }
}
