package dev.lira.android.debug

import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Process
import dev.lira.BuildConfig
import java.io.File
import java.time.ZonedDateTime
import kotlin.system.exitProcess

/** Records uncaught exceptions to a file and opens [CrashLogActivity] to show them. Debug builds only. */
object CrashLog {
    fun file(context: Context): File = File(context.filesDir, "crash/last-crash.txt")

    fun install(context: Context) {
        val app = context.applicationContext
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            try {
                val log = file(app)
                log.parentFile?.mkdirs()
                log.writeText(report(thread, error))
                app.startActivity(
                    Intent(app, CrashLogActivity::class.java)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK),
                )
            } catch (_: Throwable) {
            }
            Process.killProcess(Process.myPid())
            exitProcess(10)
        }
    }

    private fun report(thread: Thread, error: Throwable): String = buildString {
        appendLine("Lira ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE}) crashed at ${ZonedDateTime.now()}")
        appendLine("Device: ${Build.MANUFACTURER} ${Build.MODEL}, Android ${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})")
        appendLine("Thread: ${thread.name}")
        appendLine()
        appendLine(error.stackTraceToString())
        appendLine("--- logcat ---")
        append(recentLogcat())
    }

    private fun recentLogcat(): String = try {
        ProcessBuilder("logcat", "-d", "-t", "300", "--pid=${Process.myPid()}")
            .redirectErrorStream(true)
            .start()
            .inputStream.bufferedReader().use { it.readText() }
    } catch (e: Exception) {
        "unavailable: $e\n"
    }
}
