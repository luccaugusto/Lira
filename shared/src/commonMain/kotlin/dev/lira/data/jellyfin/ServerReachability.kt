package dev.lira.data.jellyfin

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withTimeoutOrNull
import org.jellyfin.sdk.api.client.exception.ApiClientException
import org.jellyfin.sdk.api.client.extensions.systemApi
import kotlin.time.Duration.Companion.seconds

enum class Reachability { Unknown, Checking, Reachable, Unreachable }

/** Whether the signed-in account's server can be reached right now. */
class ServerReachability(private val client: JellyfinClient) {
    private val _state = MutableStateFlow(Reachability.Unknown)
    val state: StateFlow<Reachability> = _state.asStateFlow()

    suspend fun check(): Reachability {
        _state.value = Reachability.Checking
        val reachable = withTimeoutOrNull(CHECK_TIMEOUT) {
            try {
                onNetwork { client.api.systemApi.getPublicSystemInfo() }
                true
            } catch (_: ApiClientException) {
                false
            }
        } ?: false
        return (if (reachable) Reachability.Reachable else Reachability.Unreachable).also { _state.value = it }
    }

    /** A request to the server just succeeded. */
    fun markReachable() {
        _state.value = Reachability.Reachable
    }

    fun reset() {
        _state.value = Reachability.Unknown
    }

    private companion object {
        val CHECK_TIMEOUT = 8.seconds
    }
}
