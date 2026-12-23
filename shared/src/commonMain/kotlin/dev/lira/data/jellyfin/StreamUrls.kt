package dev.lira.data.jellyfin

import dev.lira.downloads.DownloadQuality
import org.jellyfin.sdk.api.client.extensions.audioApi
import java.util.UUID

/** Builds song stream URLs against the current server address. The access token goes in [authHeaders], not the URL. */
class StreamUrls(private val client: JellyfinClient) {

    /** The original file, unconverted. Null while signed out. */
    fun original(trackId: String): String? {
        if (client.api.baseUrl == null) return null
        return client.api.audioApi.getAudioStreamUrl(itemId = UUID.fromString(trackId), static = true)
    }

    /** The song in [quality]: the original file, or a copy the server converts as it sends it. Null while signed out. */
    fun download(trackId: String, quality: DownloadQuality): String? {
        if (client.api.baseUrl == null) return null
        val container = quality.container ?: return original(trackId)
        return client.api.audioApi.getAudioStreamByContainerUrl(
            itemId = UUID.fromString(trackId),
            container = container,
            static = false,
            audioCodec = quality.codec,
            audioBitRate = quality.bitrateKbps?.times(1000),
            maxAudioChannels = 2,
        )
    }

    /** The headers that stream requests need; empty while signed out. */
    fun authHeaders(): Map<String, String> =
        client.api.accessToken?.let { mapOf("Authorization" to "MediaBrowser Token=\"$it\"") }.orEmpty()
}
