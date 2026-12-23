package dev.lira.android

import android.content.Context
import android.os.Build
import androidx.media3.database.StandaloneDatabaseProvider
import androidx.media3.datasource.cache.LeastRecentlyUsedCacheEvictor
import androidx.media3.datasource.cache.SimpleCache
import androidx.room.Room
import androidx.sqlite.driver.bundled.BundledSQLiteDriver
import dev.lira.BuildConfig
import dev.lira.android.downloads.AndroidBackgroundAccess
import dev.lira.android.downloads.WorkManagerDownloadScheduler
import dev.lira.android.playback.MediaPlaybackController
import dev.lira.auth.SessionStore
import dev.lira.data.db.AppDatabase
import dev.lira.data.jellyfin.NetworkMonitor
import dev.lira.downloads.BackgroundAccess
import dev.lira.downloads.DownloadScheduler
import dev.lira.downloads.DownloadStorage
import dev.lira.downloads.DownloadTransport
import dev.lira.downloads.HttpDownloadTransport
import dev.lira.playback.PlaybackController
import kotlinx.coroutines.Dispatchers
import org.jellyfin.sdk.createJellyfin
import org.jellyfin.sdk.model.ClientInfo
import org.jellyfin.sdk.model.DeviceInfo
import org.koin.android.ext.koin.androidContext
import org.koin.dsl.module
import java.io.File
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

    /** Recently streamed songs, so a short connection drop doesn't stop the music. Least recently used go first. */
    single {
        val context = androidContext()
        SimpleCache(
            File(context.cacheDir, "stream"),
            LeastRecentlyUsedCacheEvictor(STREAM_CACHE_BYTES),
            StandaloneDatabaseProvider(context),
        )
    }

    single<PlaybackController> { MediaPlaybackController(androidContext(), get(), get()) }

    /** The app's own folder on shared storage needs no permission; internal storage when it isn't mounted. */
    single {
        val context = androidContext()
        DownloadStorage(File(context.getExternalFilesDir(null) ?: context.filesDir, "downloads"))
    }
    single<DownloadTransport> { HttpDownloadTransport("Lira/${BuildConfig.VERSION_NAME}") }
    single<DownloadScheduler> { WorkManagerDownloadScheduler(androidContext()) }
    single<BackgroundAccess> { AndroidBackgroundAccess(androidContext()) }
    single<NetworkMonitor> { AndroidNetworkMonitor(androidContext()) }
}

private const val STREAM_CACHE_BYTES = 500L * 1024 * 1024

/** Jellyfin allows one session per device id, so each install gets its own instead of a hardware id. */
private fun installationId(context: Context): String {
    val prefs = context.getSharedPreferences("device", Context.MODE_PRIVATE)
    prefs.getString("id", null)?.let { return it }
    return UUID.randomUUID().toString().also { prefs.edit().putString("id", it).apply() }
}
