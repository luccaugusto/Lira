package dev.lira.playback

import dev.lira.auth.AuthState
import dev.lira.auth.SessionManager
import dev.lira.data.db.LibraryDao
import dev.lira.data.db.PlayQueueEntity
import dev.lira.data.db.QueueDao
import dev.lira.data.db.TrackEntity
import dev.lira.sync.Account
import dev.lira.sync.account
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerializationException
import kotlinx.serialization.builtins.serializer
import kotlinx.serialization.json.Json
import kotlin.random.Random

/**
 * The signed-in account's play queue. It is saved on the device as it changes and restored on start, so it survives
 * restarts and crashes. The player follows it; nothing else edits the player's song list. Call from the main thread.
 */
@OptIn(FlowPreview::class)
class QueueManager(
    sessionManager: SessionManager,
    private val queues: QueueDao,
    private val library: LibraryDao,
    private val random: Random = Random,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val serializer = PlayQueue.serializer(String.serializer())

    private val _queue = MutableStateFlow(PlayQueue<TrackEntity>())
    val queue: StateFlow<PlayQueue<TrackEntity>> = _queue.asStateFlow()

    private val restored = MutableStateFlow(false)
    private var account: Account? = null

    /** Where to resume the current song: saved while it plays, reset when the song changes. */
    var positionMs: Long = 0
        private set

    init {
        scope.launch {
            sessionManager.state.collectLatest { state ->
                when (state) {
                    is AuthState.SignedIn -> {
                        val account = state.session.account
                        if (account != this@QueueManager.account) load(account)
                        _queue.drop(1).debounce(SAVE_DELAY_MS).collect { save(account, it) }
                    }
                    AuthState.SignedOut -> {
                        account = null
                        _queue.value = PlayQueue()
                        positionMs = 0
                        restored.value = true
                    }
                    AuthState.Loading -> Unit
                }
            }
        }
    }

    suspend fun awaitRestored() {
        restored.first { it }
    }

    fun start(tracks: List<TrackEntity>, startIndex: Int?, sourceName: String) = edit { it.start(tracks, startIndex, sourceName, random) }
    fun add(tracks: List<TrackEntity>) = edit { it.add(tracks) }
    fun moveTo(uid: Long) = edit { it.moveTo(uid) }
    fun remove(uid: Long) = edit { it.remove(uid) }
    fun moveAdded(from: Int, to: Int) = edit { it.moveAdded(from, to) }
    fun moveUpcoming(from: Int, to: Int) = edit { it.moveUpcoming(from, to) }
    fun setShuffle(on: Boolean) = edit { it.setShuffle(on, random) }
    fun setRepeat(mode: RepeatMode) = edit { it.setRepeat(mode) }

    fun savePosition(positionMs: Long) {
        this.positionMs = positionMs
        val account = account ?: return
        scope.launch { ignoreFailure { queues.savePosition(account.serverId, account.userId, positionMs) } }
    }

    private fun edit(change: (PlayQueue<TrackEntity>) -> PlayQueue<TrackEntity>) {
        val before = _queue.value
        val after = change(before)
        if (after.current?.uid != before.current?.uid) positionMs = 0
        _queue.value = after
    }

    private suspend fun load(account: Account) {
        this.account = account
        restored.value = false
        val saved = queues.get(account.serverId, account.userId)
        val ids = saved?.let {
            try {
                Json.decodeFromString(serializer, it.queue)
            } catch (_: SerializationException) {
                null
            }
        }
        // Songs deleted from the server since are dropped.
        val queue = ids?.let { savedQueue ->
            val trackIds = savedQueue.flat.map { it.item }.distinct()
            val tracks = trackIds.chunked(IDS_PER_QUERY)
                .flatMap { library.tracksByIds(account.serverId, account.userId, it) }
                .associateBy { it.id }
            savedQueue.mapNotNull { tracks[it] }
        } ?: PlayQueue()
        // Something may have started playing while this loaded.
        if (_queue.value.current == null) {
            _queue.value = queue
            positionMs = if (queue.current?.item?.id == ids?.current?.item) saved?.positionMs ?: 0 else 0
        }
        restored.value = true
    }

    private suspend fun save(account: Account, queue: PlayQueue<TrackEntity>) {
        val json = withContext(Dispatchers.Default) { Json.encodeToString(serializer, queue.mapNotNull { it.id }) }
        ignoreFailure { queues.save(PlayQueueEntity(account.serverId, account.userId, json, positionMs)) }
    }

    /** A save can race sign-out, which deletes the account it belongs to. */
    private suspend fun ignoreFailure(block: suspend () -> Unit) {
        try {
            block()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
        }
    }

    private companion object {
        const val SAVE_DELAY_MS = 500L
        const val IDS_PER_QUERY = 500
    }
}
