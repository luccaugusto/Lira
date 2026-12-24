package dev.lira.di

import dev.lira.auth.SessionManager
import dev.lira.connectivity.Connectivity
import dev.lira.data.db.AppDatabase
import dev.lira.data.jellyfin.Artwork
import dev.lira.data.jellyfin.JellyfinClient
import dev.lira.data.jellyfin.JellyfinConnector
import dev.lira.data.jellyfin.JellyfinPlayServer
import dev.lira.data.jellyfin.JellyfinLibrarySource
import dev.lira.data.jellyfin.JellyfinPlaylistServer
import dev.lira.data.jellyfin.ServerReachability
import dev.lira.data.jellyfin.StreamUrls
import dev.lira.downloads.DownloadEngine
import dev.lira.downloads.DownloadSettings
import dev.lira.downloads.DownloadSource
import dev.lira.downloads.Downloads
import dev.lira.downloads.JellyfinDownloadSource
import dev.lira.downloads.LocalCovers
import dev.lira.library.LibraryRepository
import dev.lira.library.PlaylistEditor
import dev.lira.library.PlaylistServer
import dev.lira.playback.PlayHistory
import dev.lira.playback.PlayHistoryServer
import dev.lira.playback.PlayHistoryUploader
import dev.lira.playback.PlayReportServer
import dev.lira.playback.PlayReporter
import dev.lira.playback.Playability
import dev.lira.playback.QueueManager
import dev.lira.sync.LibrarySource
import dev.lira.sync.LibrarySync
import dev.lira.sync.SyncRunner
import dev.lira.ui.AppViewModel
import dev.lira.ui.MainViewModel
import dev.lira.ui.account.AccountViewModel
import dev.lira.ui.detail.AlbumViewModel
import dev.lira.ui.detail.ArtistViewModel
import dev.lira.ui.detail.PlaylistViewModel
import dev.lira.ui.downloads.DownloadsViewModel
import dev.lira.ui.home.HomeViewModel
import dev.lira.ui.library.LibraryViewModel
import dev.lira.ui.player.PlayerViewModel
import dev.lira.ui.player.QueueViewModel
import dev.lira.ui.playlists.AddToPlaylistViewModel
import dev.lira.ui.search.SearchViewModel
import dev.lira.ui.signin.SignInViewModel
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import org.koin.core.module.dsl.bind
import org.koin.core.module.dsl.createdAtStart
import org.koin.core.module.dsl.singleOf
import org.koin.core.module.dsl.viewModelOf
import org.koin.dsl.module

/**
 * Platform-independent bindings. The platform module must provide `Jellyfin`, `AppDatabase`, `SessionStore`,
 * `PlaybackController`, `DownloadStorage`, `DownloadTransport`, `DownloadScheduler`, `BackgroundAccess` and `NetworkMonitor`.
 */
val sharedModule = module {
    single { get<AppDatabase>().accountDao() }
    single { get<AppDatabase>().libraryDao() }
    single { get<AppDatabase>().queueDao() }
    single { get<AppDatabase>().downloadDao() }
    single { get<AppDatabase>().settingsDao() }
    single { get<AppDatabase>().playHistoryDao() }
    singleOf(::JellyfinClient)
    singleOf(::JellyfinConnector)
    singleOf(::ServerReachability)
    singleOf(::Connectivity)
    singleOf(::SessionManager)
    singleOf(::JellyfinLibrarySource) { bind<LibrarySource>() }
    single { LibrarySync(get(), get()) }
    singleOf(::SyncRunner)
    singleOf(::LibraryRepository)
    singleOf(::JellyfinPlaylistServer) { bind<PlaylistServer>() }
    singleOf(::PlaylistEditor)
    singleOf(::Artwork)
    singleOf(::StreamUrls)
    singleOf(::JellyfinPlayServer) { bind<PlayHistoryServer>(); bind<PlayReportServer>() }
    singleOf(::PlayHistory)
    // Eager: it sends plays recorded offline as soon as the server can be reached.
    singleOf(::PlayHistoryUploader) { createdAtStart() }
    single {
        PlayReporter(get(), get(), get<SessionManager>().account, get<Connectivity>().online, CoroutineScope(SupervisorJob() + Dispatchers.IO))
    }
    singleOf(::Playability)
    single { QueueManager(get(), get(), get()) }
    singleOf(::DownloadSettings)
    singleOf(::LocalCovers)
    singleOf(::JellyfinDownloadSource) { bind<DownloadSource>() }
    singleOf(::DownloadEngine)
    // Eager: it checks the downloaded files on start and follows syncs and sign-outs.
    singleOf(::Downloads) { createdAtStart() }

    viewModelOf(::AppViewModel)
    viewModelOf(::MainViewModel)
    viewModelOf(::SignInViewModel)
    viewModelOf(::HomeViewModel)
    viewModelOf(::LibraryViewModel)
    viewModelOf(::SearchViewModel)
    viewModelOf(::AccountViewModel)
    viewModelOf(::PlayerViewModel)
    viewModelOf(::QueueViewModel)
    viewModelOf(::DownloadsViewModel)
    // The id comes from parametersOf(id) at the call site.
    viewModelOf(::AlbumViewModel)
    viewModelOf(::ArtistViewModel)
    viewModelOf(::PlaylistViewModel)
    viewModelOf(::AddToPlaylistViewModel)
}
