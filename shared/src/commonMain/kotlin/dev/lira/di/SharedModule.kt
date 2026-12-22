package dev.lira.di

import dev.lira.auth.SessionManager
import dev.lira.data.db.AppDatabase
import dev.lira.data.jellyfin.Artwork
import dev.lira.data.jellyfin.JellyfinClient
import dev.lira.data.jellyfin.JellyfinConnector
import dev.lira.data.jellyfin.JellyfinLibrarySource
import dev.lira.data.jellyfin.ServerReachability
import dev.lira.data.jellyfin.StreamUrls
import dev.lira.playback.PlayReporter
import dev.lira.playback.QueueManager
import dev.lira.sync.LibrarySource
import dev.lira.sync.LibrarySync
import dev.lira.sync.SyncRunner
import dev.lira.ui.AppViewModel
import dev.lira.library.LibraryRepository
import dev.lira.ui.account.AccountViewModel
import dev.lira.ui.detail.AlbumViewModel
import dev.lira.ui.detail.ArtistViewModel
import dev.lira.ui.detail.PlaylistViewModel
import dev.lira.ui.home.HomeViewModel
import dev.lira.ui.library.LibraryViewModel
import dev.lira.ui.player.PlayerViewModel
import dev.lira.ui.player.QueueViewModel
import dev.lira.ui.search.SearchViewModel
import dev.lira.ui.signin.SignInViewModel
import org.koin.core.module.dsl.bind
import org.koin.core.module.dsl.singleOf
import org.koin.core.module.dsl.viewModel
import org.koin.core.module.dsl.viewModelOf
import org.koin.dsl.module

/** Platform-independent bindings. The platform module must provide `Jellyfin`, `AppDatabase`, `SessionStore` and `PlaybackController`. */
val sharedModule = module {
    single { get<AppDatabase>().accountDao() }
    single { get<AppDatabase>().libraryDao() }
    single { get<AppDatabase>().queueDao() }
    singleOf(::JellyfinClient)
    singleOf(::JellyfinConnector)
    singleOf(::ServerReachability)
    singleOf(::SessionManager)
    singleOf(::JellyfinLibrarySource) { bind<LibrarySource>() }
    single { LibrarySync(get(), get()) }
    singleOf(::SyncRunner)
    singleOf(::LibraryRepository)
    singleOf(::Artwork)
    singleOf(::StreamUrls)
    singleOf(::PlayReporter)
    single { QueueManager(get(), get(), get()) }

    viewModelOf(::AppViewModel)
    viewModelOf(::SignInViewModel)
    viewModelOf(::HomeViewModel)
    viewModelOf(::LibraryViewModel)
    viewModelOf(::SearchViewModel)
    viewModelOf(::AccountViewModel)
    viewModelOf(::PlayerViewModel)
    viewModelOf(::QueueViewModel)
    viewModel { (id: String) -> AlbumViewModel(id, get(), get(), get()) }
    viewModel { (id: String) -> ArtistViewModel(id, get(), get()) }
    viewModel { (id: String) -> PlaylistViewModel(id, get(), get(), get()) }
}
