package dev.lira.data.jellyfin

import kotlin.test.Test
import kotlin.test.assertEquals

class ServerAddressTest {
    @Test
    fun bareHostTriesHttpsThenHttpThenDefaultPort() {
        assertEquals(
            listOf("https://music.example.com", "http://music.example.com", "http://music.example.com:8096"),
            serverAddressCandidates("music.example.com"),
        )
    }

    @Test
    fun explicitSchemeIsKeptAsIs() {
        assertEquals(listOf("http://10.0.0.5:8096"), serverAddressCandidates("http://10.0.0.5:8096"))
        assertEquals(listOf("https://example.com/jellyfin"), serverAddressCandidates("HTTPS://example.com/jellyfin/"))
    }

    @Test
    fun explicitPortTriesBothSchemes() {
        assertEquals(
            listOf("https://example.com:8920", "http://example.com:8920"),
            serverAddressCandidates("  example.com:8920/ "),
        )
    }

    @Test
    fun subpathIsKept() {
        assertEquals(
            listOf("https://example.com/jf", "http://example.com/jf", "http://example.com:8096/jf"),
            serverAddressCandidates("example.com/jf"),
        )
    }

    @Test
    fun ipv6HostIsSupported() {
        assertEquals(listOf("http://[::1]:8096"), serverAddressCandidates("http://[::1]:8096"))
    }

    @Test
    fun invalidInputGivesNoCandidates() {
        assertEquals(emptyList(), serverAddressCandidates(""))
        assertEquals(emptyList(), serverAddressCandidates("   "))
        assertEquals(emptyList(), serverAddressCandidates("my server"))
        assertEquals(emptyList(), serverAddressCandidates("ftp://example.com"))
        assertEquals(emptyList(), serverAddressCandidates("https://"))
    }
}
