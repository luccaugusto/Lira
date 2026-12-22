package dev.lira.data.db

import androidx.room.ColumnInfo
import androidx.room.Entity
import androidx.room.ForeignKey
import androidx.room.Fts4
import androidx.room.FtsOptions
import androidx.room.Index

@Entity(
    tableName = "artists",
    primaryKeys = ["serverId", "userId", "id"],
    foreignKeys = [
        ForeignKey(
            entity = UserEntity::class,
            parentColumns = ["serverId", "id"],
            childColumns = ["serverId", "userId"],
            onDelete = ForeignKey.CASCADE,
        ),
    ],
    indices = [Index("serverId", "userId", "sortName")],
)
data class ArtistEntity(
    val serverId: String,
    val userId: String,
    val id: String,
    val name: String,
    @ColumnInfo(collate = ColumnInfo.NOCASE) val sortName: String,
    val imageTag: String?,
    val isFavorite: Boolean,
)

@Entity(
    tableName = "albums",
    primaryKeys = ["serverId", "userId", "id"],
    foreignKeys = [
        ForeignKey(
            entity = UserEntity::class,
            parentColumns = ["serverId", "id"],
            childColumns = ["serverId", "userId"],
            onDelete = ForeignKey.CASCADE,
        ),
    ],
    indices = [
        Index("serverId", "userId", "sortName"),
        Index("serverId", "userId", "dateCreated"),
    ],
)
data class AlbumEntity(
    val serverId: String,
    val userId: String,
    val id: String,
    val name: String,
    @ColumnInfo(collate = ColumnInfo.NOCASE) val sortName: String,
    /** The album artists as one display string, e.g. "Artist A, Artist B". */
    val artistName: String,
    val year: Int?,
    val imageTag: String?,
    val isFavorite: Boolean,
    /** Epoch milliseconds when the album was added to the server. */
    val dateCreated: Long?,
)

/** Which artists an album is credited to, in credit order. */
@Entity(
    tableName = "album_artists",
    primaryKeys = ["serverId", "userId", "albumId", "artistId"],
    foreignKeys = [
        ForeignKey(
            entity = UserEntity::class,
            parentColumns = ["serverId", "id"],
            childColumns = ["serverId", "userId"],
            onDelete = ForeignKey.CASCADE,
        ),
    ],
    indices = [Index("serverId", "userId", "artistId")],
)
data class AlbumArtistEntity(
    val serverId: String,
    val userId: String,
    val albumId: String,
    val artistId: String,
    val position: Int,
)

@Entity(
    tableName = "tracks",
    primaryKeys = ["serverId", "userId", "id"],
    foreignKeys = [
        ForeignKey(
            entity = UserEntity::class,
            parentColumns = ["serverId", "id"],
            childColumns = ["serverId", "userId"],
            onDelete = ForeignKey.CASCADE,
        ),
    ],
    indices = [
        Index("serverId", "userId", "name"),
        Index("serverId", "userId", "albumId"),
    ],
)
data class TrackEntity(
    val serverId: String,
    val userId: String,
    val id: String,
    @ColumnInfo(collate = ColumnInfo.NOCASE) val name: String,
    val albumId: String?,
    val albumName: String?,
    /** The track artists as one display string. */
    val artistNames: String,
    val discNumber: Int?,
    val trackNumber: Int?,
    val durationMs: Long?,
    /** The item whose primary image is the track's cover: the track itself or its album. */
    val imageItemId: String?,
    val imageTag: String?,
    val isFavorite: Boolean,
    val dateCreated: Long?,
)

@Entity(
    tableName = "playlists",
    primaryKeys = ["serverId", "userId", "id"],
    foreignKeys = [
        ForeignKey(
            entity = UserEntity::class,
            parentColumns = ["serverId", "id"],
            childColumns = ["serverId", "userId"],
            onDelete = ForeignKey.CASCADE,
        ),
    ],
    indices = [Index("serverId", "userId", "sortName")],
)
data class PlaylistEntity(
    val serverId: String,
    val userId: String,
    val id: String,
    val name: String,
    @ColumnInfo(collate = ColumnInfo.NOCASE) val sortName: String,
    val imageTag: String?,
)

/** A playlist's tracks in playlist order. A track may appear more than once. */
@Entity(
    tableName = "playlist_items",
    primaryKeys = ["serverId", "userId", "playlistId", "position"],
    foreignKeys = [
        ForeignKey(
            entity = UserEntity::class,
            parentColumns = ["serverId", "id"],
            childColumns = ["serverId", "userId"],
            onDelete = ForeignKey.CASCADE,
        ),
    ],
    indices = [Index("serverId", "userId", "trackId")],
)
data class PlaylistItemEntity(
    val serverId: String,
    val userId: String,
    val playlistId: String,
    val position: Int,
    val trackId: String,
)

@Entity(
    tableName = "sync_state",
    primaryKeys = ["serverId", "userId"],
    foreignKeys = [
        ForeignKey(
            entity = UserEntity::class,
            parentColumns = ["serverId", "id"],
            childColumns = ["serverId", "userId"],
            onDelete = ForeignKey.CASCADE,
        ),
    ],
)
data class SyncStateEntity(
    val serverId: String,
    val userId: String,
    /** Epoch milliseconds; the next sync fetches items the server saved after this. Null until a full sync finishes. */
    val changesSince: Long?,
    val lastDeletionCheck: Long?,
)

@Fts4(contentEntity = ArtistEntity::class, tokenizer = FtsOptions.TOKENIZER_UNICODE61, tokenizerArgs = ["remove_diacritics=1"])
@Entity(tableName = "artists_fts")
data class ArtistFts(val name: String)

@Fts4(contentEntity = AlbumEntity::class, tokenizer = FtsOptions.TOKENIZER_UNICODE61, tokenizerArgs = ["remove_diacritics=1"])
@Entity(tableName = "albums_fts")
data class AlbumFts(val name: String, val artistName: String)

@Fts4(contentEntity = TrackEntity::class, tokenizer = FtsOptions.TOKENIZER_UNICODE61, tokenizerArgs = ["remove_diacritics=1"])
@Entity(tableName = "tracks_fts")
data class TrackFts(val name: String, val artistNames: String, val albumName: String?)
