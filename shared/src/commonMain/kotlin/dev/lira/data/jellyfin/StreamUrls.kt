package dev.lira.data.jellyfin

import org.jellyfin.sdk.api.client.extensions.audioApi
import java.util.UUID

/** Builds song stream URLs against the current server address. The access token goes in [authorization], not the URL. */
class StreamUrls(private val client: JellyfinClient) {

    /** The original file, unconverted. Null while signed out. */
    fun original(trackId: String): String? {
        if (client.api.baseUrl == null) return null
        return client.api.audioApi.getAudioStreamUrl(itemId = UUID.fromString(trackId), static = true)
    }

    /** The value of the Authorization header that stream requests need. */
    fun authorization(): String? = client.api.accessToken?.let { "MediaBrowser Token=\"$it\"" }
}
