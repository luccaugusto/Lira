package dev.lira.sync

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

/** Runs library syncs in the background, outliving the screens that ask for them. */
class SyncRunner(private val sync: LibrarySync) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var job: Job? = null

    val status: StateFlow<SyncStatus> = sync.status

    /** Starts a sync unless one started here is still running. */
    fun request(account: Account) {
        if (job?.isActive == true) return
        job = scope.launch { sync.sync(account) }
    }

    /** Runs a sync and waits for it, for callers that are already in the background. */
    suspend fun syncNow(account: Account): Boolean = sync.sync(account)

    suspend fun cancel() {
        job?.cancelAndJoin()
    }
}
