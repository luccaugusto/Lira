package dev.lira.downloads

import dev.lira.sync.Account
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update

/** The cover art downloaded for the signed-in account, so covers show without the server and without disk reads. */
class LocalCovers(private val storage: DownloadStorage) {
    private val state = MutableStateFlow<Pair<Account, Set<String>>?>(null)

    /** Reads which covers [account] has on disk. Call off the main thread. */
    fun load(account: Account) {
        state.value = account to storage.coverFiles(account).map { it.name }.toSet()
    }

    fun clear() {
        state.value = null
    }

    fun added(account: Account, itemId: String, tag: String) = change(account) { it + DownloadStorage.coverName(itemId, tag) }

    fun removed(account: Account, name: String) = change(account) { it - name }

    /** A `file://` URI of the downloaded cover, or null when there is none. */
    fun uri(itemId: String, tag: String): String? {
        val (account, names) = state.value ?: return null
        if (DownloadStorage.coverName(itemId, tag) !in names) return null
        return storage.coverFile(account, itemId, tag).toURI().toString()
    }

    private fun change(account: Account, block: (Set<String>) -> Set<String>) {
        state.update { current -> if (current?.first == account) account to block(current.second) else current }
    }
}
