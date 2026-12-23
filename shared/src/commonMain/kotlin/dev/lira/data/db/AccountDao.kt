package dev.lira.data.db

import androidx.room.Dao
import androidx.room.Query
import androidx.room.Transaction
import androidx.room.Upsert

@Dao
interface AccountDao {
    @Upsert
    suspend fun upsertServer(server: ServerEntity)

    @Upsert
    suspend fun upsertUser(user: UserEntity)

    @Transaction
    suspend fun saveAccount(server: ServerEntity, user: UserEntity) {
        upsertServer(server)
        upsertUser(user)
    }

    @Query("SELECT * FROM users")
    suspend fun users(): List<UserEntity>

    @Query("DELETE FROM users WHERE serverId = :serverId AND id = :userId")
    suspend fun deleteUser(serverId: String, userId: String)

    @Query("DELETE FROM servers WHERE id = :serverId AND NOT EXISTS (SELECT 1 FROM users WHERE serverId = :serverId)")
    suspend fun deleteServerIfUnused(serverId: String)

    @Transaction
    suspend fun deleteAccount(serverId: String, userId: String) {
        deleteUser(serverId, userId)
        deleteServerIfUnused(serverId)
    }
}
