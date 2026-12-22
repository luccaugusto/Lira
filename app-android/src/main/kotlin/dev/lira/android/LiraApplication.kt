package dev.lira.android

import android.app.Application
import dev.lira.di.sharedModule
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
    }
}
