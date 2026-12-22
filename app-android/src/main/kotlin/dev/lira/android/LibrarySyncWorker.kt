package dev.lira.android

import android.content.Context
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import dev.lira.sync.SyncRunner
import dev.lira.sync.account
import org.koin.core.component.KoinComponent
import org.koin.core.component.inject
import java.util.concurrent.TimeUnit

/** Keeps the library fresh while the app is closed. */
class LibrarySyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params), KoinComponent {
    private val sessionManager: SessionManager by inject()
    private val syncRunner: SyncRunner by inject()

    override suspend fun doWork(): Result {
        if (sessionManager.state.value == AuthState.Loading) sessionManager.restore()
        val session = sessionManager.session ?: return Result.success()
        syncRunner.syncNow(session.account)
        return Result.success()
    }

    companion object {
        private const val NAME = "library-sync"

        fun schedule(context: Context) {
            val request = PeriodicWorkRequestBuilder<LibrarySyncWorker>(6, TimeUnit.HOURS)
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .build()
            WorkManager.getInstance(context).enqueueUniquePeriodicWork(NAME, ExistingPeriodicWorkPolicy.KEEP, request)
        }
    }
}
