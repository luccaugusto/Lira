use regex::Regex;
use std::sync::LazyLock;

static NON_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").unwrap());

/// Turns what the user typed into a full-text MATCH expression where every word must match the start of a word,
/// so "beat ab" finds "Abbey Road" by "The Beatles". Returns `None` when nothing searchable was typed.
pub fn fts_match_query(input: &str) -> Option<String> {
    let words: Vec<String> = NON_WORD
        .split(input)
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{w}\"*"))
        .collect();
    if words.is_empty() {
        None
    } else {
        Some(words.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_becomes_a_prefix_term() {
        assert_eq!(
            fts_match_query("beat ab").as_deref(),
            Some("\"beat\"* \"ab\"*")
        );
    }

    #[test]
    fn punctuation_and_fts_syntax_are_dropped() {
        assert_eq!(fts_match_query("AC/DC").as_deref(), Some("\"AC\"* \"DC\"*"));
        assert_eq!(
            fts_match_query("\"a\" OR -b*").as_deref(),
            Some("\"a\"* \"OR\"* \"b\"*")
        );
    }

    #[test]
    fn accented_letters_are_kept() {
        assert_eq!(
            fts_match_query("  Beyoncé ").as_deref(),
            Some("\"Beyoncé\"*")
        );
    }

    #[test]
    fn nothing_searchable_gives_none() {
        assert_eq!(fts_match_query(""), None);
        assert_eq!(fts_match_query("  ?! "), None);
    }
}
