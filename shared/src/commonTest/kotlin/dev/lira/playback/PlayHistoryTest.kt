package dev.lira.playback

import dev.lira.auth.Account
import dev.lira.data.db.PendingPlayEntity
import dev.lira.data.db.PlayHistoryDao
import kotlinx.coroutines.test.runTest
import java.io.IOException
import kotlin.test.Test
import kotlin.test.assertEquals

class PlayHistoryTest {
    private val account = Account("server", "user")
    private val dao = FakePlayHistoryDao()
    private val server = FakePlayHistoryServer()
    private val history = PlayHistory(dao, server)

    @Test
    fun sendsPendingPlaysOldestFirstAndForgetsThem() = runTest {
        history.record(account, "a", 1)
        history.record(account, "b", 2)

        history.send(account)

        assertEquals(listOf("a" to 1L, "b" to 2L), server.marked)
        assertEquals(emptyList(), dao.rows)
    }

    @Test
    fun stopsAtTheFirstFailureAndKeepsTheRest() = runTest {
        history.record(account, "a", 1)
        history.record(account, "b", 2)
        history.record(account, "c", 3)
        server.failOn = "b"

        history.send(account)

        assertEquals(listOf("a" to 1L), server.marked)
        assertEquals(listOf("b", "c"), dao.rows.map { it.trackId })

        server.failOn = null
        history.send(account)
        assertEquals(listOf("a" to 1L, "b" to 2L, "c" to 3L), server.marked)
    }

    @Test
    fun sendsOnlyTheGivenAccountsPlays() = runTest {
        history.record(Account("server", "other"), "x", 1)
        history.record(account, "a", 2)

        history.send(account)

        assertEquals(listOf("a" to 2L), server.marked)
        assertEquals(listOf("x"), dao.rows.map { it.trackId })
    }

    @Test
    fun sendsMoreThanOneBatch() = runTest {
        repeat(120) { history.record(account, "t$it", it.toLong()) }

        history.send(account)

        assertEquals(120, server.marked.size)
        assertEquals(emptyList(), dao.rows)
    }
}

internal class FakePlayHistoryServer : PlayHistoryServer {
    val marked = mutableListOf<Pair<String, Long>>()
    var failOn: String? = null

    override suspend fun markPlayed(trackId: String, playedAt: Long) {
        if (trackId == failOn) throw IOException("offline")
        marked += trackId to playedAt
    }
}

internal class FakePlayHistoryDao : PlayHistoryDao {
    val rows = mutableListOf<PendingPlayEntity>()
    private var nextId = 1L

    override suspend fun add(play: PendingPlayEntity) {
        rows += play.copy(id = nextId++)
    }

    override suspend fun oldest(serverId: String, userId: String, limit: Int) =
        rows.filter { it.serverId == serverId && it.userId == userId }.sortedBy { it.id }.take(limit)

    override suspend fun delete(id: Long) {
        rows.removeAll { it.id == id }
    }
}
