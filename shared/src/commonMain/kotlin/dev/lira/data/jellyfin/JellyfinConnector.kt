package dev.lira.data.jellyfin

import dev.lira.auth.Session
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOn
import org.jellyfin.sdk.Jellyfin
import org.jellyfin.sdk.api.client.ApiClient
import org.jellyfin.sdk.api.client.HttpClientOptions
import org.jellyfin.sdk.api.client.exception.ApiClientException
import org.jellyfin.sdk.api.client.exception.InvalidStatusException
import org.jellyfin.sdk.api.client.extensions.authenticateUserByName
import org.jellyfin.sdk.api.client.extensions.authenticateWithQuickConnect
import org.jellyfin.sdk.api.client.extensions.authenticationApi
import org.jellyfin.sdk.api.client.extensions.systemApi
import org.jellyfin.sdk.model.api.AuthenticationResult
import kotlin.time.Duration.Companion.seconds

data class ServerInfo(
    val baseUrl: String,
    val id: String,
    val name: String,
    val version: String?,
)

sealed interface ServerLookup {
    data class Found(val server: ServerInfo) : ServerLookup
    data object InvalidAddress : ServerLookup
    data object NotFound : ServerLookup
}

sealed interface SignInResult {
    data class Success(val session: Session) : SignInResult
    data object InvalidCredentials : SignInResult
    data object Unreachable : SignInResult
    data class Failed(val reason: String) : SignInResult
}

sealed interface QuickConnectState {
    /** Waiting for the user to approve [code] from another signed-in Jellyfin client. */
    data class Waiting(val code: String) : QuickConnectState
    data class Done(val result: SignInResult) : QuickConnectState
}

/** Finds a Jellyfin server from a typed address and signs a user in to it. */
class JellyfinConnector(private val jellyfin: Jellyfin) {

    suspend fun findServer(input: String): ServerLookup {
        val candidates = serverAddressCandidates(input)
        if (candidates.isEmpty()) return ServerLookup.InvalidAddress

        for (url in candidates) {
            val info = try {
                onNetwork { apiFor(url).systemApi.getPublicSystemInfo().content }
            } catch (_: ApiClientException) {
                continue
            } catch (_: IllegalArgumentException) {
                // The HTTP client rejects some addresses the candidate parser lets through.
                continue
            }
            val id = info.id ?: continue
            return ServerLookup.Found(ServerInfo(url, id, info.serverName ?: url, info.version))
        }
        return ServerLookup.NotFound
    }

    suspend fun isQuickConnectEnabled(server: ServerInfo): Boolean = try {
        onNetwork { apiFor(server.baseUrl).authenticationApi.getQuickConnectEnabled().content }
    } catch (_: ApiClientException) {
        false
    }

    suspend fun signIn(server: ServerInfo, username: String, password: String): SignInResult = authenticate(server) {
        authenticationApi.authenticateUserByName(username, password).content
    }

    fun quickConnect(server: ServerInfo): Flow<QuickConnectState> = flow {
        val api = apiFor(server.baseUrl)
        var state = api.authenticationApi.initiateQuickConnect().content
        emit(QuickConnectState.Waiting(state.code))
        while (!state.authenticated) {
            delay(QUICK_CONNECT_POLL)
            state = api.authenticationApi.getQuickConnectState(state.secret).content
        }
        val secret = state.secret
        emit(QuickConnectState.Done(authenticate(server) { authenticationApi.authenticateWithQuickConnect(secret).content }))
    }.flowOn(Dispatchers.IO)

    private suspend fun authenticate(
        server: ServerInfo,
        call: suspend ApiClient.() -> AuthenticationResult,
    ): SignInResult {
        val result = try {
            onNetwork { apiFor(server.baseUrl).call() }
        } catch (e: InvalidStatusException) {
            return if (e.status == 401 || e.status == 403) {
                SignInResult.InvalidCredentials
            } else {
                SignInResult.Failed("The server answered with HTTP ${e.status}.")
            }
        } catch (_: ApiClientException) {
            return SignInResult.Unreachable
        }

        val user = result.user
        val token = result.accessToken
        if (user == null || token == null) return SignInResult.Failed("The server did not return a session.")

        return SignInResult.Success(
            Session(
                serverId = result.serverId ?: server.id,
                serverUrl = server.baseUrl,
                serverName = server.name,
                userId = user.id.toString(),
                userName = user.name ?: "",
                accessToken = token,
            ),
        )
    }

    private fun apiFor(baseUrl: String): ApiClient = jellyfin.createApi(
        baseUrl = baseUrl,
        httpClientOptions = HttpClientOptions(connectTimeout = 5.seconds, requestTimeout = 15.seconds),
    )

    private companion object {
        val QUICK_CONNECT_POLL = 3.seconds
    }
}
