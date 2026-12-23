package dev.lira.data.db

import androidx.room.Dao
import androidx.room.Entity
import androidx.room.ForeignKey
import androidx.room.Index
import androidx.room.Insert
import androidx.room.PrimaryKey
import androidx.room.Query

/** A song played to the end while the server couldn't be told; it is sent once the server can be reached. */
@Entity(
    tableName = "pending_plays",
    foreignKeys = [
        ForeignKey(
            entity = UserEntity::class,
            parentColumns = ["serverId", "id"],
            childColumns = ["serverId", "userId"],
            onDelete = ForeignKey.CASCADE,
        ),
    ],
    indices = [Index("serverId", "userId")],
)
data class PendingPlayEntity(
    @PrimaryKey(autoGenerate = true) val id: Long = 0,
    val serverId: String,
    val userId: String,
    val trackId: String,
    /** Epoch milliseconds when the song finished. */
    val playedAt: Long,
)

@Dao
interface PlayHistoryDao {
    @Insert
    suspend fun add(play: PendingPlayEntity)

    @Query("SELECT * FROM pending_plays WHERE serverId = :serverId AND userId = :userId ORDER BY id LIMIT :limit")
    suspend fun oldest(serverId: String, userId: String, limit: Int): List<PendingPlayEntity>

    @Query("DELETE FROM pending_plays WHERE id = :id")
    suspend fun delete(id: Long)
}
