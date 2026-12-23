package dev.lira.sync

import dev.lira.auth.Account
import dev.lira.data.db.AlbumArtistEntity
import dev.lira.data.db.AlbumEntity
import dev.lira.data.db.ArtistEntity
import dev.lira.data.db.PlaylistEntity
import dev.lira.data.db.TrackEntity
import org.jellyfin.sdk.model.api.BaseItemDto
import org.jellyfin.sdk.model.api.ImageType
import java.time.LocalDateTime
import java.time.ZoneOffset

private const val TICKS_PER_MS = 10_000

/** Jellyfin sends dates as UTC without an offset. */
private val BaseItemDto.primaryImageTag: String?
    get() = imageTags?.get(ImageType.PRIMARY)

private val BaseItemDto.sortKey: String
    get() = sortName ?: name.orEmpty()

internal fun LocalDateTime.toEpochMs(): Long = toInstant(ZoneOffset.UTC).toEpochMilli()

internal fun BaseItemDto.toArtist(account: Account) = ArtistEntity(
    serverId = account.serverId,
    userId = account.userId,
    id = id.toString(),
    name = name.orEmpty(),
    sortName = sortKey,
    imageTag = primaryImageTag,
    isFavorite = userData?.isFavorite == true,
)

internal fun BaseItemDto.toAlbum(account: Account) = AlbumEntity(
    serverId = account.serverId,
    userId = account.userId,
    id = id.toString(),
    name = name.orEmpty(),
    sortName = sortKey,
    artistName = albumArtist ?: albumArtists.orEmpty().mapNotNull { it.name }.joinToString(", "),
    year = productionYear,
    imageTag = primaryImageTag,
    isFavorite = userData?.isFavorite == true,
    dateCreated = dateCreated?.toEpochMs(),
)

internal fun BaseItemDto.toAlbumCredits(account: Account): List<AlbumArtistEntity> =
    albumArtists.orEmpty()
        .distinctBy { it.id }
        .mapIndexed { index, artist ->
            AlbumArtistEntity(account.serverId, account.userId, id.toString(), artist.id.toString(), index)
        }

internal fun BaseItemDto.toTrack(account: Account): TrackEntity {
    val ownTag = primaryImageTag
    val albumTag = albumPrimaryImageTag
    val (imageItemId, imageTag) = when {
        ownTag != null -> id.toString() to ownTag
        albumTag != null && albumId != null -> albumId.toString() to albumTag
        else -> null to null
    }
    return TrackEntity(
        serverId = account.serverId,
        userId = account.userId,
        id = id.toString(),
        name = name.orEmpty(),
        albumId = albumId?.toString(),
        albumName = album,
        artistNames = artists?.takeIf { it.isNotEmpty() }?.joinToString(", ") ?: albumArtist.orEmpty(),
        discNumber = parentIndexNumber,
        trackNumber = indexNumber,
        durationMs = runTimeTicks?.div(TICKS_PER_MS),
        imageItemId = imageItemId,
        imageTag = imageTag,
        isFavorite = userData?.isFavorite == true,
        dateCreated = dateCreated?.toEpochMs(),
    )
}

internal fun BaseItemDto.toPlaylist(account: Account) = PlaylistEntity(
    serverId = account.serverId,
    userId = account.userId,
    id = id.toString(),
    name = name.orEmpty(),
    sortName = sortKey,
    imageTag = primaryImageTag,
)
