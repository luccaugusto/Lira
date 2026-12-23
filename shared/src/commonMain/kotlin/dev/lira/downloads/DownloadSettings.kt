package dev.lira.downloads

import dev.lira.data.db.SettingEntity
import dev.lira.data.db.SettingsDao
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map

/** The file each downloaded song is stored as: the original, or a smaller copy the server converts. */
enum class DownloadQuality(
    val label: String,
    /** Null for the original file. */
    val codec: String?,
    val container: String?,
    val bitrateKbps: Int?,
    val fileExtension: String,
) {
    Original("Original file", null, null, null, "orig"),
    Opus128("Opus 128 kbps", "opus", "ogg", 128, "opus128"),
    Opus192("Opus 192 kbps", "opus", "ogg", 192, "opus192"),
    Opus320("Opus 320 kbps", "opus", "ogg", 320, "opus320"),
    Aac128("AAC 128 kbps", "aac", "aac", 128, "aac128"),
    Aac192("AAC 192 kbps", "aac", "aac", 192, "aac192"),
    Aac320("AAC 320 kbps", "aac", "aac", 320, "aac320"),
}

class DownloadSettings(private val dao: SettingsDao) {
    val quality: Flow<DownloadQuality> = dao.value(QUALITY).map { stored ->
        DownloadQuality.entries.firstOrNull { it.name == stored } ?: DownloadQuality.Original
    }

    val wifiOnly: Flow<Boolean> = dao.value(WIFI_ONLY).map { it == "true" }

    /** Whether the app has already asked to run downloads without background restrictions. */
    val askedForBackground: Flow<Boolean> = dao.value(ASKED_FOR_BACKGROUND).map { it == "true" }

    suspend fun setQuality(quality: DownloadQuality) = dao.set(SettingEntity(QUALITY, quality.name))
    suspend fun setWifiOnly(on: Boolean) = dao.set(SettingEntity(WIFI_ONLY, on.toString()))
    suspend fun setAskedForBackground() = dao.set(SettingEntity(ASKED_FOR_BACKGROUND, "true"))

    private companion object {
        const val QUALITY = "download_quality"
        const val WIFI_ONLY = "download_wifi_only"
        const val ASKED_FOR_BACKGROUND = "asked_for_background"
    }
}
