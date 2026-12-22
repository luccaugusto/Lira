package dev.lira.data.jellyfin

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * Runs a Jellyfin SDK call off the main thread. The SDK reads response bodies on the calling thread,
 * which Android rejects on the main thread with an exception the SDK does not wrap.
 */
internal suspend fun <T> onNetwork(block: suspend () -> T): T = withContext(Dispatchers.IO) { block() }
