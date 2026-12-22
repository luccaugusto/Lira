package dev.lira.data.db

import androidx.room.Entity
import androidx.room.ForeignKey
import androidx.room.PrimaryKey

@Entity(tableName = "servers")
data class ServerEntity(
    @PrimaryKey val id: String,
    val url: String,
    val name: String,
)

/** Every per-account table references this row, so deleting it removes that account's data. */
@Entity(
    tableName = "users",
    primaryKeys = ["serverId", "id"],
    foreignKeys = [
        ForeignKey(
            entity = ServerEntity::class,
            parentColumns = ["id"],
            childColumns = ["serverId"],
            onDelete = ForeignKey.CASCADE,
        ),
    ],
)
data class UserEntity(
    val serverId: String,
    val id: String,
    val name: String,
)
