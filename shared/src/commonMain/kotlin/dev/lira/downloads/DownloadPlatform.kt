package dev.lira.downloads

/** Runs the download engine in the background, where the platform lets it outlive the app. */
interface DownloadScheduler {
    /** Starts the engine unless it is already running. With [restart], a running or waiting engine starts over. */
    fun start(wifiOnly: Boolean, restart: Boolean = false)

    fun cancel()
}

/** The phone's restrictions on running in the background, which can stop downloads. */
interface BackgroundAccess {
    val isRestricted: Boolean

    /** Asks the user to let the app run without battery restrictions. */
    fun requestUnrestricted()

    /** Opens the phone maker's own autostart setting; false when the phone has none. */
    fun openAutostartSettings(): Boolean
}
