package dev.lira.sync

import dev.lira.auth.Account
import dev.lira.data.db.AlbumArtistEntity
import dev.lira.data.db.AlbumEntity
import dev.lira.data.db.ArtistEntity
import dev.lira.data.db.LibraryDao
import dev.lira.data.db.PlaylistEntity
import dev.lira.data.db.PlaylistItemEntity
import dev.lira.data.db.SyncStateEntity
import dev.lira.data.db.TrackEntity
import kotlinx.coroutines.test.runTest
import org.jellyfin.sdk.api.client.exception.ApiClientException
import org.jellyfin.sdk.model.api.BaseItemDto
import org.jellyfin.sdk.model.api.BaseItemKind
import org.jellyfin.sdk.model.api.MediaType
import org.jellyfin.sdk.model.api.NameGuidPair
import java.lang.reflect.Proxy
import java.util.UUID
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertIs
import kotlin.test.assertNull
import kotlin.test.assertTrue
import kotlin.time.Duration.Companion.days
import kotlin.time.Duration.Companion.minutes

class LibrarySyncTest {
    private val account = Account("server", "user")
    private val source = FakeSource()
    private val dao = FakeDao()
    private var clock = 1_000_000_000L
    private val sync = LibrarySync(source, dao) { clock }

    private val artist = item(BaseItemKind.MUSIC_ARTIST, "Artist")
    private val album = item(BaseItemKind.MUSIC_ALBUM, "Album", albumArtists = listOf(NameGuidPair("Artist", artist.id)))
    private val track1 = item(BaseItemKind.AUDIO, "One")
    private val track2 = item(BaseItemKind.AUDIO, "Two")
    private val playlist = item(BaseItemKind.PLAYLIST, "Mix")

    @Test
    fun firstSyncLoadsTheWholeLibrary() = runTest {
        source.add(artist, album, track1, track2, playlist)
        source.playlistTracks[playlist.id.toString()] = listOf(track2.id.toString(), track1.id.toString(), track2.id.toString())
        source.favorites += track2.id.toString()
        source.serverTime = 42L

        assertTrue(sync.sync(account))

        assertEquals(setOf(artist.id.toString()), dao.artists.keys)
        assertEquals(setOf(album.id.toString()), dao.albums.keys)
        assertEquals(setOf(track1.id.toString(), track2.id.toString()), dao.tracks.keys)
        assertEquals(listOf(AlbumArtistEntity("server", "user", album.id.toString(), artist.id.toString(), 0)), dao.credits)
        assertEquals(
            listOf(track2, track1, track2).map { it.id.toString() },
            dao.playlistItems[playlist.id.toString()]!!.map { it.trackId },
        )
        assertTrue(dao.tracks.getValue(track2.id.toString()).isFavorite)
        assertFalse(dao.tracks.getValue(track1.id.toString()).isFavorite)
        assertEquals(SyncStateEntity("server", "user", changesSince = 42L, lastDeletionCheck = clock), dao.state)
        assertNull(source.changedSinceSeen.single { it.first == LibraryKind.Tracks }.second)
    }

    @Test
    fun laterSyncsAskOnlyForChangesAndSkipArtists() = runTest {
        source.add(artist, album, track1)
        source.serverTime = 50.minutes.inWholeMilliseconds
        sync.sync(account)
        source.changedSinceSeen.clear()
        clock += 1.days.inWholeMilliseconds

        sync.sync(account)

        val kinds = source.changedSinceSeen.map { it.first }
        assertEquals(listOf(LibraryKind.Albums, LibraryKind.Tracks, LibraryKind.Playlists), kinds)
        assertTrue(source.changedSinceSeen.all { it.second == 45.minutes.inWholeMilliseconds })
    }

    @Test
    fun albumArtistsMissingLocallyAreFetched() = runTest {
        source.add(artist, album)
        source.albumArtistsListed = false

        sync.sync(account)

        assertEquals(setOf(artist.id.toString()), dao.artists.keys)
    }

    @Test
    fun weeklyCheckRemovesDeletedItemsAndFetchesMissedOnes() = runTest {
        source.add(artist, album, track1, track2)
        sync.sync(account)
        val track3 = item(BaseItemKind.AUDIO, "Three")
        source.remove(track2)
        source.add(track3)
        // An incremental sync would miss track3, as the server reports no changes.
        source.hideChanges = true
        clock += 8.days.inWholeMilliseconds

        sync.sync(account)

        assertEquals(setOf(track1.id.toString(), track3.id.toString()), dao.tracks.keys)
        assertEquals(clock, dao.state!!.lastDeletionCheck)
    }

    @Test
    fun unreachableServerFailsWithoutSavingProgress() = runTest {
        source.add(track1)
        source.failing = true

        assertFalse(sync.sync(account))

        assertIs<SyncStatus.Failed>(sync.status.value)
        assertNull(dao.state)
    }

    private fun item(type: BaseItemKind, name: String, albumArtists: List<NameGuidPair>? = null) = BaseItemDto(
        id = UUID.randomUUID(),
        type = type,
        name = name,
        albumArtists = albumArtists,
        mediaType = if (type == BaseItemKind.AUDIO || type == BaseItemKind.PLAYLIST) MediaType.AUDIO else MediaType.UNKNOWN,
    )
}

private class FakeSource : LibrarySource {
    private val items = mutableListOf<BaseItemDto>()
    val playlistTracks = mutableMapOf<String, List<String>>()
    val favorites = mutableSetOf<String>()
    val changedSinceSeen = mutableListOf<Pair<LibraryKind, Long?>>()
    var serverTime: Long? = null
    var albumArtistsListed = true
    var hideChanges = false
    var failing = false

    fun add(vararg added: BaseItemDto) {
        items += added
    }

    fun remove(removed: BaseItemDto) {
        items -= removed
    }

    private fun of(kind: LibraryKind) = items.filter { it.type == kind.type }.let { list ->
        if (kind == LibraryKind.Artists && !albumArtistsListed) emptyList() else list
    }

    override suspend fun items(kind: LibraryKind, start: Int, limit: Int, changedSince: Long?): RemotePage {
        if (failing) throw ApiClientException("offline")
        if (start == 0) changedSinceSeen += kind to changedSince
        val all = if (hideChanges && changedSince != null) emptyList() else of(kind)
        return RemotePage(all.drop(start).take(limit), all.size, serverTime)
    }

    override suspend fun itemsByIds(kind: LibraryKind, ids: List<String>) =
        items.filter { it.type == kind.type && it.id.toString() in ids }

    override suspend fun ids(kind: LibraryKind) = of(kind).map { it.id.toString() }.toSet()

    override suspend fun favoriteIds(kind: LibraryKind) =
        of(kind).map { it.id.toString() }.filter { it in favorites }.toSet()

    override suspend fun playlistTrackIds(playlistId: String) = playlistTracks[playlistId].orEmpty()

    private val LibraryKind.type
        get() = when (this) {
            LibraryKind.Artists -> BaseItemKind.MUSIC_ARTIST
            LibraryKind.Albums -> BaseItemKind.MUSIC_ALBUM
            LibraryKind.Tracks -> BaseItemKind.AUDIO
            LibraryKind.Playlists -> BaseItemKind.PLAYLIST
        }
}

/** Keeps the sync's writes in maps; the UI queries are not used by the sync and throw. */
private class FakeDao : LibraryDao by unsupported() {
    val artists = mutableMapOf<String, ArtistEntity>()
    val albums = mutableMapOf<String, AlbumEntity>()
    val tracks = mutableMapOf<String, TrackEntity>()
    val playlists = mutableMapOf<String, PlaylistEntity>()
    val credits = mutableListOf<AlbumArtistEntity>()
    val playlistItems = mutableMapOf<String, List<PlaylistItemEntity>>()
    var state: SyncStateEntity? = null

    override suspend fun upsertArtists(artists: List<ArtistEntity>) = artists.forEach { this.artists[it.id] = it }
    override suspend fun upsertTracks(tracks: List<TrackEntity>) = tracks.forEach { this.tracks[it.id] = it }
    override suspend fun upsertPlaylists(playlists: List<PlaylistEntity>) = playlists.forEach { this.playlists[it.id] = it }

    override suspend fun saveAlbums(serverId: String, userId: String, albums: List<AlbumEntity>, credits: List<AlbumArtistEntity>) {
        albums.forEach { this.albums[it.id] = it }
        val ids = albums.map { it.id }.toSet()
        this.credits.removeAll { it.albumId in ids }
        this.credits += credits
    }

    override suspend fun replacePlaylistItems(serverId: String, userId: String, playlistId: String, items: List<PlaylistItemEntity>) {
        playlistItems[playlistId] = items
    }

    override suspend fun missingArtistIds(serverId: String, userId: String) =
        credits.map { it.artistId }.distinct().filter { it !in artists }

    override suspend fun artistIds(serverId: String, userId: String) = artists.keys.toList()
    override suspend fun albumIds(serverId: String, userId: String) = albums.keys.toList()
    override suspend fun trackIds(serverId: String, userId: String) = tracks.keys.toList()
    override suspend fun playlistIds(serverId: String, userId: String) = playlists.keys.toList()

    override suspend fun deleteArtists(serverId: String, userId: String, ids: List<String>) {
        artists.keys.removeAll(ids.toSet())
    }

    override suspend fun deleteAlbums(serverId: String, userId: String, ids: List<String>) {
        albums.keys.removeAll(ids.toSet())
        credits.removeAll { it.albumId in ids }
    }

    override suspend fun deleteTracks(serverId: String, userId: String, ids: List<String>) {
        tracks.keys.removeAll(ids.toSet())
    }

    override suspend fun deletePlaylists(serverId: String, userId: String, ids: List<String>) {
        playlists.keys.removeAll(ids.toSet())
        playlistItems.keys.removeAll(ids.toSet())
    }

    override suspend fun setFavoriteArtists(serverId: String, userId: String, ids: List<String>) =
        artists.replaceAll { id, a -> a.copy(isFavorite = id in ids) }

    override suspend fun setFavoriteAlbums(serverId: String, userId: String, ids: List<String>) =
        albums.replaceAll { id, a -> a.copy(isFavorite = id in ids) }

    override suspend fun setFavoriteTracks(serverId: String, userId: String, ids: List<String>) =
        tracks.replaceAll { id, t -> t.copy(isFavorite = id in ids) }

    override suspend fun syncState(serverId: String, userId: String) = state

    override suspend fun saveSyncState(state: SyncStateEntity) {
        this.state = state
    }
}

private fun unsupported(): LibraryDao = Proxy.newProxyInstance(
    LibraryDao::class.java.classLoader,
    arrayOf(LibraryDao::class.java),
) { _, method, _ -> throw UnsupportedOperationException(method.name) } as LibraryDao
