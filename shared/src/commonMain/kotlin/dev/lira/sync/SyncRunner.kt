package dev.lira.sync

import dev.lira.auth.Account
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import java.util.concurrent.CopyOnWriteArrayList

/** Runs library syncs in the background, outliving the screens that ask for them. */
class SyncRunner(private val sync: LibrarySync) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var job: Job? = null
    private val listeners = CopyOnWriteArrayList<suspend (Account) -> Unit>()

    val status: StateFlow<SyncStatus> = sync.status

    /** [listener] runs after each sync that succeeds, before the sync counts as finished. */
    fun onSynced(listener: suspend (Account) -> Unit) {
        listeners += listener
    }

    /** Starts a sync unless one started here is still running. */
    fun request(account: Account) {
        if (job?.isActive == true) return
        job = scope.launch { run(account) }
    }

    /** Runs a sync and waits for it, for callers that are already in the background. */
    suspend fun syncNow(account: Account): Boolean = run(account)

    suspend fun cancel() {
        job?.cancelAndJoin()
    }

    private suspend fun run(account: Account): Boolean {
        val synced = sync.sync(account)
        if (synced) listeners.forEach { it(account) }
        return synced
    }
}
