package dev.lira.library

/**
 * Turns what the user typed into a full-text MATCH expression where every word must match the start of a word,
 * so "beat ab" finds "Abbey Road" by "The Beatles". Returns null when nothing searchable was typed.
 */
fun ftsMatchQuery(input: String): String? {
    val words = input.split(NON_WORD).filter { it.isNotEmpty() }
    if (words.isEmpty()) return null
    return words.joinToString(" ") { "\"$it\"*" }
}

private val NON_WORD = Regex("""[^\p{L}\p{N}]+""")
