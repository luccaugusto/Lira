package dev.lira.android

import android.app.Application
import dev.lira.di.sharedModule
import org.koin.android.ext.koin.androidContext
import org.koin.core.context.startKoin

class LiraApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        startKoin {
            androidContext(this@LiraApplication)
            modules(androidModule, sharedModule)
        }
    }
}
