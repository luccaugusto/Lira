package dev.lira.util

import kotlinx.coroutines.CancellationException

/** Runs [block] and returns its result, or null when it fails. Cancellation still propagates. */
internal inline fun <T> ignoringFailures(block: () -> T): T? = try {
    block()
} catch (e: CancellationException) {
    throw e
} catch (_: Exception) {
    null
}
