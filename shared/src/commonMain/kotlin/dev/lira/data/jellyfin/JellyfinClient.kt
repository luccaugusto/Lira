package dev.lira.data.jellyfin

import dev.lira.auth.Session
import org.jellyfin.sdk.Jellyfin
import org.jellyfin.sdk.api.client.ApiClient

/** The API client for the signed-in account; it has no server or token while signed out. */
class JellyfinClient(jellyfin: Jellyfin) {
    val api: ApiClient = jellyfin.createApi()

    fun use(session: Session) {
        api.update(baseUrl = session.serverUrl, accessToken = session.accessToken)
    }

    fun clear() {
        api.update(baseUrl = null, accessToken = null)
    }
}
