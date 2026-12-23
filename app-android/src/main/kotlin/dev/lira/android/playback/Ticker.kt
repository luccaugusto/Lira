package dev.lira.android.playback

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.time.Duration

/** Runs [action] [every] so often while [on] is true. Returns the job to cancel once it isn't, or null when it isn't. */
fun CoroutineScope.tickWhile(on: Boolean, every: Duration, action: () -> Unit): Job? {
    if (!on) return null
    return launch {
        while (true) {
            delay(every)
            action()
        }
    }
}
