package dev.lira.ui

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.lira.connectivity.Connectivity
import dev.lira.downloads.Downloads
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

class MainViewModel(connectivity: Connectivity, private val downloads: Downloads) : ViewModel() {
    val online: StateFlow<Boolean> = connectivity.online

    /** See [Downloads.askForBackground]. */
    val askForBackground: StateFlow<Boolean> = downloads.askForBackground

    fun allowBackground() {
        downloads.requestUnrestricted()
        backgroundPromptDone()
    }

    fun openAutostartSettings() = downloads.openAutostartSettings()

    fun backgroundPromptDone() {
        viewModelScope.launch { downloads.backgroundPromptDone() }
    }
}
