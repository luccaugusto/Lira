package dev.lira.ui.search

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Clear
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.lira.ui.components.AlbumRow
import dev.lira.ui.components.ArtistRow
import dev.lira.ui.components.BackScaffold
import dev.lira.ui.components.EmptyMessage
import dev.lira.ui.components.SectionTitle
import dev.lira.ui.components.TrackRow
import org.koin.compose.viewmodel.koinViewModel

@Composable
fun SearchScreen(
    onAlbum: (String) -> Unit,
    onArtist: (String) -> Unit,
    onBack: () -> Unit,
    onAddToPlaylist: (String) -> Unit,
    viewModel: SearchViewModel = koinViewModel(),
) {
    val query by viewModel.query.collectAsStateWithLifecycle()
    val results by viewModel.results.collectAsStateWithLifecycle()
    val trackStatus by viewModel.trackStatus.collectAsStateWithLifecycle()

    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }

    BackScaffold(onBack = onBack) { padding ->
        Column(Modifier.fillMaxSize().padding(padding)) {
            OutlinedTextField(
                value = query,
                onValueChange = viewModel::onQueryChange,
                placeholder = { Text("Artists, albums or songs") },
                leadingIcon = { Icon(Icons.Default.Search, contentDescription = null) },
                trailingIcon = {
                    if (query.isNotEmpty()) {
                        IconButton(onClick = { viewModel.onQueryChange("") }) {
                            Icon(Icons.Default.Clear, contentDescription = "Clear")
                        }
                    }
                },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 16.dp).focusRequester(focus),
            )

            when {
                query.isBlank() -> EmptyMessage("Search works offline too: it looks through the library saved on this phone.")
                results.isEmpty -> EmptyMessage("Nothing found for “$query”.")
                else -> LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 16.dp)) {
                    if (results.artists.isNotEmpty()) {
                        item { SectionTitle("Artists") }
                        items(results.artists, key = { "artist-${it.id}" }) { ArtistRow(it) { onArtist(it.id) } }
                    }
                    if (results.albums.isNotEmpty()) {
                        item { SectionTitle("Albums") }
                        items(results.albums, key = { "album-${it.id}" }) { AlbumRow(it) { onAlbum(it.id) } }
                    }
                    if (results.tracks.isNotEmpty()) {
                        item { SectionTitle("Songs") }
                        items(results.tracks, key = { "track-${it.id}" }) { TrackRow(it, trackStatus.playable(it.id), trackStatus.state(it.id), onClick = { viewModel.play(it) }, onAddToQueue = { viewModel.addToQueue(it) }, onAddToPlaylist = { onAddToPlaylist(it.id) }) }
                    }
                }
            }
        }
    }
}
