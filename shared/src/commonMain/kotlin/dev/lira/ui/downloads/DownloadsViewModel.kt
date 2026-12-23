package dev.lira.ui.downloads

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.auth.SessionManager
import dev.lira.data.db.CollectionKind
import dev.lira.data.db.DownloadCollectionRow
import dev.lira.data.db.DownloadSummary
import dev.lira.downloads.ActiveDownload
import dev.lira.downloads.BackgroundAccess
import dev.lira.downloads.DownloadEngine
import dev.lira.downloads.DownloadQuality
import dev.lira.downloads.Downloads
import dev.lira.sync.account
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class DownloadsViewModel(
    sessionManager: SessionManager,
    private val downloads: Downloads,
    private val background: BackgroundAccess,
    engine: DownloadEngine,
) : ViewModel() {
    private val account = checkNotNull(sessionManager.session).account

    val summary: StateFlow<DownloadSummary?> = downloads.summary(account).state(null)
    val collections: StateFlow<List<DownloadCollectionRow>> = downloads.collections(account).state(emptyList())
    val active: StateFlow<List<ActiveDownload>> = engine.active.map { it.values.sortedBy(ActiveDownload::name) }.state(emptyList())
    val quality: StateFlow<DownloadQuality?> = downloads.quality.state(null)
    val wifiOnly: StateFlow<Boolean> = downloads.wifiOnly.state(false)

    private val _freeBytes = MutableStateFlow<Long?>(null)
    val freeBytes: StateFlow<Long?> = _freeBytes.asStateFlow()

    private val _backgroundRestricted = MutableStateFlow(false)
    val backgroundRestricted: StateFlow<Boolean> = _backgroundRestricted.asStateFlow()

    /** Reads what changes outside the app: free space and the battery setting. */
    fun refresh() {
        _backgroundRestricted.value = background.isRestricted
        viewModelScope.launch { _freeBytes.value = withContext(Dispatchers.IO) { downloads.freeBytes() } }
    }

    fun setQuality(quality: DownloadQuality) {
        viewModelScope.launch { downloads.setQuality(quality) }
    }

    fun setWifiOnly(on: Boolean) {
        viewModelScope.launch { downloads.setWifiOnly(on) }
    }

    fun retryFailed() {
        viewModelScope.launch { downloads.retryFailed(account) }
    }

    fun remove(collection: DownloadCollectionRow) {
        viewModelScope.launch { downloads.remove(account, collection.kind, collection.id) }
    }

    fun removeAll() {
        viewModelScope.launch {
            downloads.removeAll(account)
            refresh()
        }
    }

    fun allowBackground() = background.requestUnrestricted()

    fun openAutostartSettings() = background.openAutostartSettings()

    private fun <T> Flow<T>.state(initial: T) = stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), initial)

    companion object {
        fun title(collection: DownloadCollectionRow): String = when (collection.kind) {
            CollectionKind.Favourites -> "Favourites"
            else -> collection.name ?: "No longer in the library"
        }
    }
}
