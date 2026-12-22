package dev.lira.data.jellyfin

import dev.lira.sync.LibraryKind
import dev.lira.sync.LibrarySource
import dev.lira.sync.RemotePage
import org.jellyfin.sdk.api.client.Response
import org.jellyfin.sdk.api.client.extensions.artistApi
import org.jellyfin.sdk.api.client.extensions.libraryApi
import org.jellyfin.sdk.api.client.extensions.playlistApi
import org.jellyfin.sdk.model.api.BaseItemDto
import org.jellyfin.sdk.model.api.BaseItemDtoQueryResult
import org.jellyfin.sdk.model.api.BaseItemKind
import org.jellyfin.sdk.model.api.ItemFields
import org.jellyfin.sdk.model.api.ItemFilter
import org.jellyfin.sdk.model.api.ItemSortBy
import org.jellyfin.sdk.model.api.MediaType
import org.jellyfin.sdk.model.api.request.GetAlbumArtistsRequest
import org.jellyfin.sdk.model.api.request.GetItemsRequest
import org.jellyfin.sdk.model.api.request.GetPlaylistItemsRequest
import java.time.Instant
import java.time.LocalDateTime
import java.time.ZoneOffset
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.time.format.DateTimeParseException
import java.util.UUID

// The album artists endpoint is deprecated without a replacement that lists album artists only.
@Suppress("DEPRECATION")
class JellyfinLibrarySource(private val client: JellyfinClient) : LibrarySource {

    override suspend fun items(kind: LibraryKind, start: Int, limit: Int, changedSince: Long?): RemotePage {
        val response = onNetwork {
            when (kind) {
                LibraryKind.Artists -> client.api.artistApi.getAlbumArtists(
                    GetAlbumArtistsRequest(
                        startIndex = start,
                        limit = limit,
                        fields = FIELDS,
                        sortBy = listOf(ItemSortBy.SORT_NAME),
                        enableUserData = true,
                        enableImages = true,
                        imageTypeLimit = 1,
                    ),
                )
                else -> client.api.libraryApi.getItems(
                    itemsRequest(kind).copy(
                        startIndex = start,
                        limit = limit,
                        minDateLastSaved = changedSince?.toUtcDateTime(),
                        sortBy = listOf(ItemSortBy.SORT_NAME),
                    ),
                )
            }
        }
        return RemotePage(response.content.items.filter { kind.accepts(it) }, response.content.totalRecordCount, response.serverTime())
    }

    override suspend fun itemsByIds(kind: LibraryKind, ids: List<String>) = if (ids.isEmpty()) {
        emptyList()
    } else {
        val request = itemsRequest(kind).copy(ids = ids.map(UUID::fromString), includeItemTypes = listOf(kind.itemKind))
        onNetwork { client.api.libraryApi.getItems(request) }.content.items.filter { kind.accepts(it) }
    }

    override suspend fun ids(kind: LibraryKind): Set<String> = collectIds { start ->
        when (kind) {
            LibraryKind.Artists -> client.api.artistApi.getAlbumArtists(
                GetAlbumArtistsRequest(startIndex = start, limit = ID_PAGE, enableUserData = false, enableImages = false),
            )
            else -> client.api.libraryApi.getItems(
                itemsRequest(kind).copy(
                    startIndex = start,
                    limit = ID_PAGE,
                    fields = emptyList(),
                    enableUserData = false,
                    enableImages = false,
                ),
            )
        }
    }

    override suspend fun favoriteIds(kind: LibraryKind): Set<String> = collectIds { start ->
        when (kind) {
            LibraryKind.Artists -> client.api.artistApi.getAlbumArtists(
                GetAlbumArtistsRequest(
                    startIndex = start,
                    limit = ID_PAGE,
                    filters = listOf(ItemFilter.IS_FAVORITE),
                    enableUserData = false,
                    enableImages = false,
                ),
            )
            else -> client.api.libraryApi.getItems(
                itemsRequest(kind).copy(
                    startIndex = start,
                    limit = ID_PAGE,
                    filters = listOf(ItemFilter.IS_FAVORITE),
                    fields = emptyList(),
                    enableUserData = false,
                    enableImages = false,
                ),
            )
        }
    }

    override suspend fun playlistTrackIds(playlistId: String): List<String> {
        val ids = mutableListOf<String>()
        var start = 0
        do {
            val page = onNetwork {
                client.api.playlistApi.getPlaylistItems(
                    GetPlaylistItemsRequest(
                        playlistId = UUID.fromString(playlistId),
                        startIndex = start,
                        limit = ID_PAGE,
                        enableImages = false,
                        enableUserData = false,
                    ),
                )
            }.content
            page.items.filter { it.type == BaseItemKind.AUDIO }.mapTo(ids) { it.id.toString() }
            start += page.items.size
        } while (page.items.isNotEmpty() && start < page.totalRecordCount)
        return ids
    }

    private suspend fun collectIds(fetch: suspend (start: Int) -> Response<BaseItemDtoQueryResult>): Set<String> {
        val ids = mutableSetOf<String>()
        var start = 0
        do {
            val page = onNetwork { fetch(start) }.content
            page.items.mapTo(ids) { it.id.toString() }
            start += page.items.size
        } while (page.items.isNotEmpty() && start < page.totalRecordCount)
        return ids
    }

    private fun itemsRequest(kind: LibraryKind) = GetItemsRequest(
        includeItemTypes = listOf(kind.itemKind),
        mediaTypes = if (kind == LibraryKind.Tracks) listOf(MediaType.AUDIO) else null,
        recursive = true,
        fields = FIELDS,
        enableUserData = true,
        enableImages = true,
        imageTypeLimit = 1,
    )

    private companion object {
        const val ID_PAGE = 2000
        val FIELDS = listOf(ItemFields.SORT_NAME, ItemFields.DATE_CREATED)
    }
}

private val LibraryKind.itemKind: BaseItemKind
    get() = when (this) {
        LibraryKind.Artists -> BaseItemKind.MUSIC_ARTIST
        LibraryKind.Albums -> BaseItemKind.MUSIC_ALBUM
        LibraryKind.Tracks -> BaseItemKind.AUDIO
        LibraryKind.Playlists -> BaseItemKind.PLAYLIST
    }

/** Jellyfin keeps video playlists in the same folder as music ones. */
private fun LibraryKind.accepts(item: BaseItemDto): Boolean =
    this != LibraryKind.Playlists || item.mediaType == MediaType.AUDIO || item.mediaType == MediaType.UNKNOWN

private fun Long.toUtcDateTime(): LocalDateTime = LocalDateTime.ofInstant(Instant.ofEpochMilli(this), ZoneOffset.UTC)

private fun Response<*>.serverTime(): Long? = getHeader("Date")?.let {
    try {
        ZonedDateTime.parse(it, DateTimeFormatter.RFC_1123_DATE_TIME).toInstant().toEpochMilli()
    } catch (_: DateTimeParseException) {
        null
    }
}
