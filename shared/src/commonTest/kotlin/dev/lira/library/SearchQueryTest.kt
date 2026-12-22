package dev.lira.library

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class SearchQueryTest {
    @Test
    fun everyWordBecomesAPrefixTerm() {
        assertEquals("\"beat\"* \"ab\"*", ftsMatchQuery("beat ab"))
    }

    @Test
    fun punctuationAndFtsSyntaxAreDropped() {
        assertEquals("\"AC\"* \"DC\"*", ftsMatchQuery("AC/DC"))
        assertEquals("\"a\"* \"OR\"* \"b\"*", ftsMatchQuery("\"a\" OR -b*"))
    }

    @Test
    fun accentedLettersAreKept() {
        assertEquals("\"Beyoncé\"*", ftsMatchQuery("  Beyoncé "))
    }

    @Test
    fun nothingSearchableGivesNull() {
        assertNull(ftsMatchQuery(""))
        assertNull(ftsMatchQuery("  ?! "))
    }
}
