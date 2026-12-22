package dev.lira.data.db

import androidx.room.Dao
import androidx.room.Entity
import androidx.room.ForeignKey
import androidx.room.Query
import androidx.room.Upsert

/** An account's play queue, saved so it survives restarts. [queue] is the queue as JSON, holding song ids only. */
@Entity(
    tableName = "play_queue",
    primaryKeys = ["serverId", "userId"],
    foreignKeys = [
        ForeignKey(
            entity = UserEntity::class,
            parentColumns = ["serverId", "id"],
            childColumns = ["serverId", "userId"],
            onDelete = ForeignKey.CASCADE,
        ),
    ],
)
data class PlayQueueEntity(
    val serverId: String,
    val userId: String,
    val queue: String,
    val positionMs: Long,
)

@Dao
interface QueueDao {
    @Query("SELECT * FROM play_queue WHERE serverId = :serverId AND userId = :userId")
    suspend fun get(serverId: String, userId: String): PlayQueueEntity?

    @Upsert
    suspend fun save(queue: PlayQueueEntity)

    @Query("UPDATE play_queue SET positionMs = :positionMs WHERE serverId = :serverId AND userId = :userId")
    suspend fun savePosition(serverId: String, userId: String, positionMs: Long)
}
