package dev.lira.android

import android.app.Application
import androidx.media3.datasource.cache.SimpleCache
import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import dev.lira.di.sharedModule
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.koin.android.ext.android.get
import org.koin.android.ext.koin.androidContext
import org.koin.core.context.startKoin

class LiraApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        // The Jellyfin SDK logs through kotlin-logging, which otherwise looks for SLF4J and crashes without it.
        System.setProperty("kotlin-logging-to-android-native", "true")
        startKoin {
            androidContext(this@LiraApplication)
            modules(androidModule, sharedModule)
        }
        LibrarySyncWorker.schedule(this)
        clearStreamCacheOnSignOut()
    }

    /** Streamed songs are the account's data too, so they go with it. */
    private fun clearStreamCacheOnSignOut() {
        val sessionManager = get<SessionManager>()
        MainScope().launch {
            sessionManager.state.filter { it == AuthState.SignedOut }.collect {
                val cache = get<SimpleCache>()
                withContext(Dispatchers.IO) { cache.keys.toList().forEach(cache::removeResource) }
            }
        }
    }
}
