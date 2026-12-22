package dev.lira.android

import android.content.Context
import android.os.Build
import androidx.room.Room
import androidx.sqlite.driver.bundled.BundledSQLiteDriver
import dev.lira.BuildConfig
import dev.lira.auth.SessionStore
import dev.lira.data.db.AppDatabase
import kotlinx.coroutines.Dispatchers
import org.jellyfin.sdk.createJellyfin
import org.jellyfin.sdk.model.ClientInfo
import org.jellyfin.sdk.model.DeviceInfo
import org.koin.android.ext.koin.androidContext
import org.koin.dsl.module
import java.util.UUID

val androidModule = module {
    single {
        val context = androidContext()
        createJellyfin {
            this.context = context
            clientInfo = ClientInfo(name = "Lira", version = BuildConfig.VERSION_NAME)
            deviceInfo = DeviceInfo(id = installationId(context), name = Build.MODEL)
        }
    }

    single {
        val context = androidContext()
        Room.databaseBuilder<AppDatabase>(context, context.getDatabasePath(AppDatabase.FILE_NAME).absolutePath)
            .setDriver(BundledSQLiteDriver())
            .setQueryCoroutineContext(Dispatchers.IO)
            .build()
    }

    single<SessionStore> { KeystoreSessionStore(androidContext()) }
}

/** Jellyfin allows one session per device id, so each install gets its own instead of a hardware id. */
private fun installationId(context: Context): String {
    val prefs = context.getSharedPreferences("device", Context.MODE_PRIVATE)
    prefs.getString("id", null)?.let { return it }
    return UUID.randomUUID().toString().also { prefs.edit().putString("id", it).apply() }
}
