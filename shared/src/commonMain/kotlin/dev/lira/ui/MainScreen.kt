package dev.lira.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Home
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.NavDestination.Companion.hasRoute
import androidx.navigation.NavDestination.Companion.hierarchy
import androidx.navigation.NavGraph.Companion.findStartDestination
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.toRoute
import dev.lira.ui.account.AccountScreen
import dev.lira.ui.components.BackgroundAccessPrompt
import dev.lira.ui.components.LibraryIcon
import dev.lira.ui.components.OfflineBar
import dev.lira.ui.detail.AlbumScreen
import dev.lira.ui.detail.ArtistScreen
import dev.lira.ui.detail.PlaylistScreen
import dev.lira.ui.downloads.DownloadsScreen
import dev.lira.ui.home.HomeScreen
import dev.lira.ui.library.LibraryScreen
import dev.lira.ui.player.MiniPlayer
import dev.lira.ui.player.NowPlayingScreen
import dev.lira.ui.player.QueueScreen
import dev.lira.ui.playlists.AddToPlaylistScreen
import dev.lira.ui.search.SearchScreen
import kotlinx.serialization.Serializable
import org.koin.compose.viewmodel.koinViewModel
import kotlin.reflect.KClass

@Serializable private data object HomeRoute
@Serializable private data object SearchRoute
@Serializable private data object LibraryRoute
@Serializable private data object AccountRoute
@Serializable private data class AlbumRoute(val id: String)
@Serializable private data class ArtistRoute(val id: String)
@Serializable private data class PlaylistRoute(val id: String)
@Serializable private data object NowPlayingRoute
@Serializable private data object QueueRoute
@Serializable private data object DownloadsRoute
@Serializable private data class AddToPlaylistRoute(val trackId: String)

private class TopLevel(val route: Any, val routeClass: KClass<*>, val label: String, val icon: ImageVector)

private val topLevel = listOf(
    TopLevel(HomeRoute, HomeRoute::class, "Home", Icons.Default.Home),
    TopLevel(LibraryRoute, LibraryRoute::class, "Library", LibraryIcon),
)

/** The signed-in app: bottom navigation between Home and Library, with detail pages and the full player on top. */
@Composable
fun MainScreen(viewModel: MainViewModel = koinViewModel()) {
    val nav = rememberNavController()
    val backStackEntry by nav.currentBackStackEntryAsState()
    val destination = backStackEntry?.destination
    val online by viewModel.online.collectAsStateWithLifecycle()
    val askForBackground by viewModel.askForBackground.collectAsStateWithLifecycle()

    if (askForBackground) {
        BackgroundAccessPrompt(
            onAllow = viewModel::allowBackground,
            onAutostartSettings = viewModel::openAutostartSettings,
            onDismiss = viewModel::backgroundPromptDone,
        )
    }

    val fullScreen = destination?.hasRoute(NowPlayingRoute::class) == true || destination?.hasRoute(QueueRoute::class) == true

    Scaffold(
        bottomBar = {
            if (!fullScreen) {
                Column {
                    if (!online) OfflineBar()
                    MiniPlayer(onOpen = { nav.navigate(NowPlayingRoute) { launchSingleTop = true } })
                    NavigationBar {
                        topLevel.forEach { item ->
                            NavigationBarItem(
                                selected = destination?.hierarchy?.any { it.hasRoute(item.routeClass) } == true,
                                onClick = {
                                    nav.navigate(item.route) {
                                        popUpTo(nav.graph.findStartDestination().id) { saveState = true }
                                        launchSingleTop = true
                                        restoreState = true
                                    }
                                },
                                icon = { Icon(item.icon, contentDescription = null) },
                                label = { Text(item.label) },
                            )
                        }
                    }
                }
            }
        },
    ) { padding ->
        val onAlbum: (String) -> Unit = { nav.navigate(AlbumRoute(it)) }
        val onArtist: (String) -> Unit = { nav.navigate(ArtistRoute(it)) }
        val onPlaylist: (String) -> Unit = { nav.navigate(PlaylistRoute(it)) }
        val onBack: () -> Unit = { nav.popBackStack() }
        val onSearch: () -> Unit = { nav.navigate(SearchRoute) { launchSingleTop = true } }
        val onAddToPlaylist: (String) -> Unit = { nav.navigate(AddToPlaylistRoute(it)) }

        NavHost(
            navController = nav,
            startDestination = HomeRoute,
            modifier = Modifier.padding(padding).consumeWindowInsets(padding),
        ) {
            composable<HomeRoute> { HomeScreen(onAlbum, onPlaylist, onSearch, onAccount = { nav.navigate(AccountRoute) }) }
            composable<SearchRoute> { SearchScreen(onAlbum, onArtist, onBack, onAddToPlaylist) }
            composable<LibraryRoute> { LibraryScreen(onAlbum, onArtist, onPlaylist, onSearch, onAddToPlaylist) }
            composable<AccountRoute> { AccountScreen(onBack, onDownloads = { nav.navigate(DownloadsRoute) }) }
            composable<DownloadsRoute> { DownloadsScreen(onBack, onAlbum, onPlaylist) }
            composable<AlbumRoute> { AlbumScreen(it.toRoute<AlbumRoute>().id, onBack, onArtist, onAddToPlaylist) }
            composable<ArtistRoute> { ArtistScreen(it.toRoute<ArtistRoute>().id, onBack, onAlbum) }
            composable<PlaylistRoute> { PlaylistScreen(it.toRoute<PlaylistRoute>().id, onBack, onAddToPlaylist) }
            composable<NowPlayingRoute> {
                NowPlayingScreen(
                    onClose = onBack,
                    onAlbum = { id -> nav.navigate(AlbumRoute(id)) { popUpTo<NowPlayingRoute> { inclusive = true } } },
                    onQueue = { nav.navigate(QueueRoute) { launchSingleTop = true } },
                )
            }
            composable<QueueRoute> { QueueScreen(onBack) }
            composable<AddToPlaylistRoute> { AddToPlaylistScreen(it.toRoute<AddToPlaylistRoute>().trackId, onBack) }
        }
    }
}
