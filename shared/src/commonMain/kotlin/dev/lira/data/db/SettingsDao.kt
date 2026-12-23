package dev.lira.data.db

import androidx.room.Dao
import androidx.room.Entity
import androidx.room.PrimaryKey
import androidx.room.Query
import androidx.room.Upsert
import kotlinx.coroutines.flow.Flow

/** App-wide settings, shared by every account on the device. */
@Entity(tableName = "settings")
data class SettingEntity(
    @PrimaryKey val name: String,
    val value: String,
)

@Dao
interface SettingsDao {
    @Query("SELECT value FROM settings WHERE name = :name")
    fun value(name: String): Flow<String?>

    @Upsert
    suspend fun set(setting: SettingEntity)
}
