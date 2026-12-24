package dev.lira.ui.playlists

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.paging.cachedIn
import androidx.paging.compose.collectAsLazyPagingItems
import androidx.paging.compose.itemKey
import dev.lira.auth.Account
import dev.lira.auth.SessionManager
import dev.lira.auth.account
import dev.lira.library.LibraryRepository
import dev.lira.library.PlaylistEditException
import dev.lira.library.PlaylistEditor
import dev.lira.ui.components.BackScaffold
import dev.lira.ui.components.PlaylistListRow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import org.koin.compose.viewmodel.koinViewModel
import org.koin.core.parameter.parametersOf

sealed interface PlaylistEdit {
    data object Idle : PlaylistEdit
    data object Working : PlaylistEdit
    data class Failed(val reason: String) : PlaylistEdit
    data class Done(val playlistId: String) : PlaylistEdit
}

/** Runs one playlist change at a time and reports it through [PlaylistEdit]. */
class PlaylistEdits(private val viewModel: ViewModel, private val editor: PlaylistEditor, private val account: Account) {
    private val _state = MutableStateFlow<PlaylistEdit>(PlaylistEdit.Idle)
    val state: StateFlow<PlaylistEdit> = _state.asStateFlow()

    fun create(name: String, trackIds: List<String> = emptyList()) = run { editor.create(account, name.trim(), trackIds) }

    fun add(playlistId: String, trackIds: List<String>) = run {
        editor.add(account, playlistId, trackIds)
        playlistId
    }

    fun reset() {
        _state.value = PlaylistEdit.Idle
    }

    private fun run(edit: suspend () -> String) {
        if (_state.value == PlaylistEdit.Working) return
        _state.value = PlaylistEdit.Working
        viewModel.viewModelScope.launch {
            _state.value = try {
                PlaylistEdit.Done(edit())
            } catch (e: PlaylistEditException) {
                PlaylistEdit.Failed(e.message.orEmpty())
            }
        }
    }
}

class AddToPlaylistViewModel(
    private val trackId: String,
    sessionManager: SessionManager,
    library: LibraryRepository,
    editor: PlaylistEditor,
) : ViewModel() {
    private val account = checkNotNull(sessionManager.session).account
    private val edits = PlaylistEdits(this, editor, account)
    val state: StateFlow<PlaylistEdit> = edits.state
    val playlists = library.playlists(account).cachedIn(viewModelScope)

    fun add(playlistId: String) = edits.add(playlistId, listOf(trackId))
    fun create(name: String) = edits.create(name, listOf(trackId))
    fun reset() = edits.reset()
}

/** Picks a playlist to add the song [trackId] to, or creates one with it; goes back once it is added. */
@Composable
fun AddToPlaylistScreen(trackId: String, onBack: () -> Unit) {
    val viewModel = koinViewModel<AddToPlaylistViewModel>(key = "add-to-playlist-$trackId") { parametersOf(trackId) }
    val state by viewModel.state.collectAsStateWithLifecycle()
    val playlists = viewModel.playlists.collectAsLazyPagingItems()
    var naming by remember { mutableStateOf(false) }

    LaunchedEffect(state) {
        if (state is PlaylistEdit.Done) onBack()
    }

    if (naming) {
        NewPlaylistDialog(state, onCreate = viewModel::create, onDismiss = { naming = false })
    }

    BackScaffold("Add to playlist", onBack) { padding ->
        Column(Modifier.fillMaxSize().padding(padding)) {
            if (state == PlaylistEdit.Working) LinearProgressIndicator(Modifier.fillMaxWidth())
            (state as? PlaylistEdit.Failed)?.takeIf { !naming }?.let { ErrorText(it.reason, Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) }
            LazyColumn(Modifier.fillMaxSize()) {
                item(key = "new") { NewPlaylistRow(onClick = {
                    viewModel.reset()
                    naming = true
                }) }
                items(count = playlists.itemCount, key = playlists.itemKey { it.id }) { index ->
                    val playlist = playlists[index]
                    if (playlist != null) {
                        PlaylistListRow(playlist) { if (state != PlaylistEdit.Working) viewModel.add(playlist.id) }
                    } else {
                        Spacer(Modifier.height(72.dp))
                    }
                }
            }
        }
    }
}

@Composable
fun NewPlaylistRow(onClick: () -> Unit) {
    ListItem(
        onClick = onClick,
        leadingContent = { Icon(Icons.Default.Add, contentDescription = null, modifier = Modifier.size(56.dp).padding(12.dp)) },
    ) { Text("New playlist") }
}

/** Asks for the new playlist's name; [state] shows the creation going on or why it failed. */
@Composable
fun NewPlaylistDialog(state: PlaylistEdit, onCreate: (String) -> Unit, onDismiss: () -> Unit) {
    var name by remember { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    val working = state == PlaylistEdit.Working

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("New playlist") },
        text = {
            Column {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    placeholder = { Text("Name") },
                    singleLine = true,
                    enabled = !working,
                    modifier = Modifier.fillMaxWidth().focusRequester(focus),
                )
                (state as? PlaylistEdit.Failed)?.let { ErrorText(it.reason, Modifier.padding(top = 8.dp)) }
            }
        },
        confirmButton = {
            TextButton(onClick = { onCreate(name) }, enabled = name.isNotBlank() && !working) { Text("Create") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

@Composable
private fun ErrorText(text: String, modifier: Modifier = Modifier) {
    Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error, modifier = modifier)
}
