package dev.lira.data.jellyfin

import dev.lira.downloads.LocalCovers
import org.jellyfin.sdk.api.client.extensions.imageApi
import org.jellyfin.sdk.model.api.ImageType
import java.util.UUID

/** Builds cover art URLs against the current server address, so stored rows survive an address change. */
class Artwork(private val client: JellyfinClient, private val localCovers: LocalCovers) {

    /**
     * The downloaded cover when there is one, otherwise the server's. Null when there is no image or no server;
     * [tag] keeps image caches correct when the art changes.
     */
    fun url(itemId: String?, tag: String?, sizePx: Int): String? {
        if (itemId == null || tag == null) return null
        return localCovers.uri(itemId, tag) ?: remoteUrl(itemId, tag, sizePx)
    }

    fun remoteUrl(itemId: String, tag: String, sizePx: Int): String? {
        if (client.api.baseUrl == null) return null
        return client.api.imageApi.getItemImageUrl(
            itemId = UUID.fromString(itemId),
            imageType = ImageType.PRIMARY,
            maxWidth = sizePx,
            maxHeight = sizePx,
            quality = 90,
            tag = tag,
        )
    }
}
