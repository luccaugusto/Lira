package dev.lira.ui.downloads

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.auth.SessionManager
import dev.lira.auth.account
import dev.lira.data.db.DownloadCollectionRow
import dev.lira.data.db.DownloadSummary
import dev.lira.data.db.FailedDownload
import dev.lira.downloads.ActiveDownload
import dev.lira.downloads.DownloadQuality
import dev.lira.downloads.Downloads
import dev.lira.ui.stateIn
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

class DownloadsViewModel(sessionManager: SessionManager, private val downloads: Downloads) : ViewModel() {
    private val account = checkNotNull(sessionManager.session).account

    val summary: StateFlow<DownloadSummary?> = downloads.summary(account).stateIn(this, null)
    val failed: StateFlow<List<FailedDownload>> = downloads.failed(account).stateIn(this, emptyList())
    val collections: StateFlow<List<DownloadCollectionRow>> = downloads.collections(account).stateIn(this, emptyList())
    val active: StateFlow<List<ActiveDownload>> = downloads.active.map { it.values.sortedBy(ActiveDownload::name) }.stateIn(this, emptyList())
    val quality: StateFlow<DownloadQuality?> = downloads.quality.stateIn(this, null)
    val wifiOnly: StateFlow<Boolean> = downloads.wifiOnly.stateIn(this, false)

    private val _freeBytes = MutableStateFlow<Long?>(null)
    val freeBytes: StateFlow<Long?> = _freeBytes.asStateFlow()

    private val _backgroundRestricted = MutableStateFlow(false)
    val backgroundRestricted: StateFlow<Boolean> = _backgroundRestricted.asStateFlow()

    /** Reads what changes outside the app: free space and the battery setting. */
    fun refresh() {
        _backgroundRestricted.value = downloads.isBackgroundRestricted
        viewModelScope.launch { _freeBytes.value = downloads.freeBytes() }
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
        viewModelScope.launch { downloads.removeAll(account) }
    }

    fun allowBackground() = downloads.requestUnrestricted()

    fun openAutostartSettings() = downloads.openAutostartSettings()
}
