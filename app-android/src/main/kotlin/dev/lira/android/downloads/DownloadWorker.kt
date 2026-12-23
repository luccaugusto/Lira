package dev.lira.android.downloads

import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.pm.ServiceInfo
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.ForegroundInfo
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import dev.lira.data.db.DownloadSummary
import dev.lira.downloads.ActiveDownload
import dev.lira.downloads.DownloadEngine
import dev.lira.downloads.DownloadScheduler
import dev.lira.downloads.Downloads
import dev.lira.downloads.EngineResult
import dev.lira.sync.account
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.launch
import kotlinx.coroutines.delay
import org.koin.core.component.KoinComponent
import org.koin.core.component.inject
import java.util.concurrent.TimeUnit

/** Runs the download engine as a foreground worker, so the phone doesn't stop it in the background. */
class DownloadWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params), KoinComponent {
    private val sessionManager: SessionManager by inject()
    private val engine: DownloadEngine by inject()
    private val downloads: Downloads by inject()

    override suspend fun doWork(): Result {
        if (sessionManager.state.value == AuthState.Loading) sessionManager.restore()
        val account = sessionManager.session?.account ?: return Result.success()
        createChannel()
        val foreground = try {
            setForeground(foregroundInfo(null, emptyMap()))
            true
        } catch (_: IllegalStateException) {
            // Android 12+ refuses to start a foreground service from the background; download without one.
            false
        }
        val result = coroutineScope {
            // Only the foreground notification goes away with the worker, so no other one is posted.
            val notifier = if (!foreground) null else launch {
                combine(downloads.summary(account), engine.active) { summary, active -> summary to active }
                    .conflate()
                    .collect { (summary, active) ->
                        notify(foregroundInfo(summary, active))
                        delay(NOTIFICATION_INTERVAL_MS)
                    }
            }
            engine.run(account).also { notifier?.cancel() }
        }
        return when (result) {
            EngineResult.Finished -> Result.success()
            EngineResult.RetryLater -> Result.retry()
        }
    }

    override suspend fun getForegroundInfo(): ForegroundInfo = foregroundInfo(null, emptyMap())

    private fun notify(info: ForegroundInfo) {
        try {
            applicationContext.getSystemService(NotificationManager::class.java).notify(info.notificationId, info.notification)
        } catch (_: SecurityException) {
            // Notifications are not allowed.
        }
    }

    private fun foregroundInfo(summary: DownloadSummary?, active: Map<String, ActiveDownload>): ForegroundInfo {
        val left = summary?.let { it.queued + it.downloading }
        val builder = NotificationCompat.Builder(applicationContext, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle(if (left != null) "Downloading $left ${if (left == 1) "song" else "songs"}" else "Downloading songs")
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
        active.values.firstOrNull()?.let { builder.setContentText(it.name) }
        if (summary != null && left != null) {
            val total = summary.done + left
            builder.setProgress(total, summary.done, false)
        } else {
            builder.setProgress(0, 0, true)
        }
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ForegroundInfo(NOTIFICATION_ID, builder.build(), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        } else {
            ForegroundInfo(NOTIFICATION_ID, builder.build())
        }
    }

    private fun createChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = applicationContext.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel(CHANNEL, "Downloads", NotificationManager.IMPORTANCE_LOW))
    }

    private companion object {
        const val CHANNEL = "downloads"
        const val NOTIFICATION_ID = 2
        const val NOTIFICATION_INTERVAL_MS = 1_000L
    }
}

class WorkManagerDownloadScheduler(private val context: Context) : DownloadScheduler {
    override fun start(wifiOnly: Boolean, restart: Boolean) {
        val request = OneTimeWorkRequestBuilder<DownloadWorker>()
            .setConstraints(
                Constraints.Builder()
                    .setRequiredNetworkType(if (wifiOnly) NetworkType.UNMETERED else NetworkType.CONNECTED)
                    .build(),
            )
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
            .build()
        val policy = if (restart) ExistingWorkPolicy.REPLACE else ExistingWorkPolicy.KEEP
        WorkManager.getInstance(context).enqueueUniqueWork(NAME, policy, request)
    }

    override fun cancel() {
        WorkManager.getInstance(context).cancelUniqueWork(NAME)
    }

    private companion object {
        const val NAME = "downloads"
    }
}
