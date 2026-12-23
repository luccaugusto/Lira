package dev.lira.downloads

import dev.lira.auth.Account
import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import dev.lira.auth.account
import dev.lira.data.db.AccountDao
import dev.lira.data.db.CollectionKind
import dev.lira.data.db.CollectionProgress
import dev.lira.data.db.DownloadCollectionEntity
import dev.lira.data.db.DownloadCollectionRow
import dev.lira.data.db.DownloadDao
import dev.lira.data.db.DownloadState
import dev.lira.data.db.DownloadSummary
import dev.lira.sync.SyncRunner
import dev.lira.util.ignoringFailures
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File
import kotlin.time.Clock

/** Whether a collection is downloaded, and how many of its songs are on the device. */
data class CollectionStatus(val downloaded: Boolean, val total: Int, val done: Int) {
    val complete: Boolean get() = downloaded && done >= total
}

/**
 * The signed-in account's downloads. The user picks collections (albums, playlists, Favourites); the songs they
 * include are worked out from the library, so a downloaded playlist follows its changes on every sync.
 * A song stays downloaded while any downloaded collection includes it.
 *
 * On start the database is checked against the files on disk: missing files are downloaded again and files
 * that belong to nothing are deleted. Signing out deletes the account's files.
 */
@OptIn(ExperimentalCoroutinesApi::class)
class Downloads(
    sessionManager: SessionManager,
    syncRunner: SyncRunner,
    private val dao: DownloadDao,
    private val accounts: AccountDao,
    private val storage: DownloadStorage,
    private val engine: DownloadEngine,
    private val covers: LocalCovers,
    private val settings: DownloadSettings,
    private val scheduler: DownloadScheduler,
    private val background: BackgroundAccess,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val mutex = Mutex()

    private val account: StateFlow<Account?> = sessionManager.state
        .map { (it as? AuthState.SignedIn)?.session?.account }
        .stateIn(scope, SharingStarted.Eagerly, null)

    /** The download state of each of the signed-in account's songs that has one. */
    val states: StateFlow<Map<String, DownloadState>> = account
        .flatMapLatest { account ->
            account?.let { dao.states(it.serverId, it.userId).map { rows -> rows.associate { row -> row.trackId to row.state } } }
                ?: flowOf(emptyMap())
        }
        .stateIn(scope, SharingStarted.Eagerly, emptyMap())

    /** Songs downloading right now, by id. */
    val active: StateFlow<Map<String, ActiveDownload>> = engine.active

    /** Whether the phone may stop downloads in the background. It can change while the app runs. */
    val isBackgroundRestricted: Boolean get() = background.isRestricted

    private val _askForBackground = MutableStateFlow(false)

    /** True after the first download when the phone may stop downloads in the background; see [BackgroundAccess]. */
    val askForBackground: StateFlow<Boolean> = _askForBackground.asStateFlow()

    val quality: Flow<DownloadQuality> = settings.quality
    val wifiOnly: Flow<Boolean> = settings.wifiOnly

    init {
        scope.launch {
            sessionManager.state.collectLatest { state ->
                when (state) {
                    is AuthState.SignedIn -> startUp(state.session.account)
                    AuthState.SignedOut -> ignoringFailures {
                        scheduler.cancel()
                        covers.clear()
                        val kept = accounts.users().map { Account(it.serverId, it.id) }.toSet()
                        withContext(Dispatchers.IO) { storage.deleteAccountsExcept(kept) }
                    }
                    AuthState.Loading -> Unit
                }
            }
        }
        syncRunner.onSynced { reconcile(it) }
    }

    fun status(account: Account, kind: CollectionKind, id: String): Flow<CollectionStatus> {
        val progress = when (kind) {
            CollectionKind.Album -> dao.albumProgress(account.serverId, account.userId, id)
            CollectionKind.Playlist -> dao.playlistProgress(account.serverId, account.userId, id)
            CollectionKind.Favourites -> dao.favouritesProgress(account.serverId, account.userId)
        }
        return combine(dao.isCollectionDownloaded(account.serverId, account.userId, kind, id.forKind(kind)), progress) { downloaded, p: CollectionProgress ->
            CollectionStatus(downloaded, p.total, p.done)
        }
    }

    fun summary(account: Account): Flow<DownloadSummary> = dao.summary(account.serverId, account.userId)

    fun collections(account: Account): Flow<List<DownloadCollectionRow>> = dao.collections(account.serverId, account.userId)

    suspend fun add(account: Account, kind: CollectionKind, id: String) {
        dao.addCollection(
            DownloadCollectionEntity(account.serverId, account.userId, kind, id.forKind(kind), Clock.System.now().toEpochMilliseconds()),
        )
        if (!settings.askedForBackground.first() && background.isRestricted) _askForBackground.value = true
        reconcile(account)
    }

    suspend fun remove(account: Account, kind: CollectionKind, id: String) {
        dao.removeCollection(account.serverId, account.userId, kind, id.forKind(kind))
        reconcile(account)
    }

    suspend fun setDownloaded(account: Account, kind: CollectionKind, id: String, on: Boolean) =
        if (on) add(account, kind, id) else remove(account, kind, id)

    suspend fun removeAll(account: Account) = mutex.withLock {
        scheduler.cancel()
        dao.removeAll(account.serverId, account.userId)
        withContext(Dispatchers.IO) {
            storage.deleteAccount(account)
            covers.load(account)
        }
    }

    suspend fun retryFailed(account: Account) {
        dao.requeueAllFailed(account.serverId, account.userId)
        scheduler.start(settings.wifiOnly.first(), restart = true)
    }

    suspend fun setQuality(quality: DownloadQuality) = settings.setQuality(quality)

    suspend fun setWifiOnly(on: Boolean) {
        settings.setWifiOnly(on)
        val account = account.value ?: return
        if (hasWork(account)) scheduler.start(on, restart = true)
    }

    suspend fun backgroundPromptDone() {
        _askForBackground.value = false
        settings.setAskedForBackground()
    }

    fun requestUnrestricted() = background.requestUnrestricted()

    fun openAutostartSettings() = background.openAutostartSettings()

    suspend fun freeBytes(): Long = withContext(Dispatchers.IO) { storage.freeBytes() }

    /** The downloaded file of the signed-in account's song, or null when it isn't downloaded. */
    suspend fun localFile(trackId: String): File? {
        val account = account.value ?: return null
        val name = dao.doneFileName(account.serverId, account.userId, trackId) ?: return null
        return File(storage.accountDir(account), name)
    }

    /**
     * Queues the songs downloaded collections include, deletes the ones nothing includes, and starts the engine.
     * Failures are dropped: download upkeep must never take the app down, e.g. when signed out meanwhile.
     */
    suspend fun reconcile(account: Account) {
        ignoringFailures {
            mutex.withLock {
                dao.enqueueWanted(account.serverId, account.userId)
                val unwanted = dao.unwanted(account.serverId, account.userId).map { it.trackId }
                if (unwanted.isNotEmpty()) {
                    unwanted.chunked(IDS_PER_QUERY).forEach { dao.delete(account.serverId, account.userId, it) }
                    val ids = unwanted.toSet()
                    withContext(Dispatchers.IO) {
                        storage.songFiles(account).filter { DownloadStorage.trackIdOf(it) in ids }.forEach(File::delete)
                    }
                    deleteUnusedCovers(account)
                }
            }
            if (hasWork(account)) scheduler.start(settings.wifiOnly.first())
        }
    }

    private suspend fun startUp(account: Account) {
        ignoringFailures {
            mutex.withLock {
                withContext(Dispatchers.IO) { covers.load(account) }
                verifyFiles(account)
            }
            reconcile(account)
        }
    }

    private suspend fun verifyFiles(account: Account) {
        val rows = dao.all(account.serverId, account.userId).associateBy { it.trackId }
        val dir = storage.accountDir(account)
        val missing = withContext(Dispatchers.IO) {
            rows.values.filter { it.state == DownloadState.Done && (it.fileName == null || File(dir, it.fileName).length() != it.sizeBytes) }
        }
        missing.map { it.trackId }.chunked(IDS_PER_QUERY).forEach { dao.requeue(account.serverId, account.userId, it) }
        withContext(Dispatchers.IO) {
            storage.songFiles(account).forEach { file ->
                val row = rows[DownloadStorage.trackIdOf(file)]
                // A song still downloading keeps its partial files; a finished one keeps only its own file.
                val belongs = row != null && (row.state != DownloadState.Done || file.name == row.fileName)
                if (!belongs) file.delete()
            }
        }
        deleteUnusedCovers(account)
    }

    private suspend fun deleteUnusedCovers(account: Account) {
        val used = dao.coverKeys(account.serverId, account.userId).map { DownloadStorage.coverName(it.itemId, it.tag) }.toSet()
        withContext(Dispatchers.IO) {
            storage.coverFiles(account).filter { it.name !in used }.forEach {
                it.delete()
                covers.removed(account, it.name)
            }
        }
    }

    private suspend fun hasWork(account: Account): Boolean {
        val summary = dao.summary(account.serverId, account.userId).first()
        return summary.queued + summary.downloading > 0 || engine.hasRetryable(account)
    }

    private fun String.forKind(kind: CollectionKind) = if (kind == CollectionKind.Favourites) "" else this

    private companion object {
        const val IDS_PER_QUERY = 500
    }
}
