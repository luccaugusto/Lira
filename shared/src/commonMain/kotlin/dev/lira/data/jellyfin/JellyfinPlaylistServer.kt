package dev.lira.data.jellyfin

import dev.lira.library.PlaylistEditException
import dev.lira.library.PlaylistServer
import org.jellyfin.sdk.api.client.exception.ApiClientException
import org.jellyfin.sdk.api.client.exception.InvalidStatusException
import org.jellyfin.sdk.api.client.extensions.playlistApi
import org.jellyfin.sdk.model.api.CreatePlaylistDto
import org.jellyfin.sdk.model.api.MediaType
import java.util.UUID

class JellyfinPlaylistServer(private val client: JellyfinClient) : PlaylistServer {

    override suspend fun create(userId: String, name: String, trackIds: List<String>): String = call {
        client.api.playlistApi.createPlaylist(
            CreatePlaylistDto(
                name = name,
                ids = trackIds.map(UUID::fromString),
                userId = UUID.fromString(userId),
                mediaType = MediaType.AUDIO,
                users = emptyList(),
                isPublic = false,
            ),
        ).content.id
    }

    override suspend fun add(userId: String, playlistId: String, trackIds: List<String>) {
        call {
            client.api.playlistApi.addItemToPlaylist(
                playlistId = UUID.fromString(playlistId),
                ids = trackIds.map(UUID::fromString),
                userId = UUID.fromString(userId),
            )
        }
    }

    private suspend fun <T> call(block: suspend () -> T): T = try {
        onNetwork(block)
    } catch (e: InvalidStatusException) {
        throw PlaylistEditException(
            if (e.status == 401 || e.status == 403) "You can't change this playlist." else "The server answered with HTTP ${e.status}.",
        )
    } catch (_: ApiClientException) {
        throw PlaylistEditException("Couldn't reach the server.")
    }
}
