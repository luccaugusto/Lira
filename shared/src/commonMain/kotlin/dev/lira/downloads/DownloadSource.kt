package dev.lira.downloads

import dev.lira.data.jellyfin.Artwork
import dev.lira.data.jellyfin.StreamUrls

/** Where the download engine fetches songs and covers from. Null URLs mean signed out. */
interface DownloadSource {
    fun songUrl(trackId: String, quality: DownloadQuality): String?
    fun coverUrl(itemId: String, tag: String): String?
    fun headers(): Map<String, String>
}

class JellyfinDownloadSource(private val streamUrls: StreamUrls, private val artwork: Artwork) : DownloadSource {
    override fun songUrl(trackId: String, quality: DownloadQuality) = streamUrls.download(trackId, quality)

    override fun coverUrl(itemId: String, tag: String) = artwork.remoteUrl(itemId, tag, COVER_PX)

    override fun headers(): Map<String, String> = streamUrls.authorization()?.let { mapOf("Authorization" to it) }.orEmpty()

    private companion object {
        const val COVER_PX = 512
    }
}
