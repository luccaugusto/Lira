package dev.lira.android

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import dev.lira.data.jellyfin.NetworkMonitor
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** Follows the default network; connected means it offers internet access, as airplane mode does not. */
class AndroidNetworkMonitor(context: Context) : NetworkMonitor {
    private val manager = context.getSystemService(ConnectivityManager::class.java)
    private val _isConnected = MutableStateFlow(manager.getNetworkCapabilities(manager.activeNetwork).hasInternet())
    override val isConnected: StateFlow<Boolean> = _isConnected.asStateFlow()

    init {
        manager.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            private var current: Network? = null

            override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
                current = network
                _isConnected.value = capabilities.hasInternet()
            }

            // When the default network switches, the old one may be reported lost after the new one arrived.
            override fun onLost(network: Network) {
                if (network != current) return
                current = null
                _isConnected.value = false
            }
        })
    }

    private fun NetworkCapabilities?.hasInternet() = this?.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) == true
}
