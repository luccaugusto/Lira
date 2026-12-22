package dev.lira.di

import dev.lira.auth.SessionManager
import dev.lira.data.db.AppDatabase
import dev.lira.data.jellyfin.JellyfinClient
import dev.lira.data.jellyfin.JellyfinConnector
import dev.lira.data.jellyfin.ServerReachability
import dev.lira.ui.AppViewModel
import dev.lira.ui.home.HomeViewModel
import dev.lira.ui.signin.SignInViewModel
import org.koin.core.module.dsl.singleOf
import org.koin.core.module.dsl.viewModelOf
import org.koin.dsl.module

/** Platform-independent bindings. The platform module must provide `Jellyfin`, `AppDatabase` and `SessionStore`. */
val sharedModule = module {
    single { get<AppDatabase>().accountDao() }
    singleOf(::JellyfinClient)
    singleOf(::JellyfinConnector)
    singleOf(::ServerReachability)
    singleOf(::SessionManager)

    viewModelOf(::AppViewModel)
    viewModelOf(::SignInViewModel)
    viewModelOf(::HomeViewModel)
}
