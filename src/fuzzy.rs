use std::fmt;

use unicode_normalization::UnicodeNormalization;

/// Default normalized Levenshtein similarity threshold for [`SongName`] equality.
pub const DEFAULT_SIMILARITY_THRESHOLD: f64 = 0.85;

/// Normalize a song title before fuzzy comparison:
/// 1. Unicode NFKC normalization (folds full-width ASCII, half-width katakana, etc.).
/// 2. Unicode lowercase folding.
/// 3. Strips apostrophes and sentence punctuation; collapses all other
///    non-alphanumeric separators and whitespace into single spaces.
pub fn normalize_song_name(input: &str) -> String {
    let folded: String = input.nfkc().collect::<String>().to_lowercase();
    let mut normalized = String::with_capacity(folded.len());
    let mut pending_space = false;

    for ch in folded.chars() {
        if ch.is_alphanumeric() {
            if pending_space && !normalized.is_empty() {
                normalized.push(' ');
            }
            pending_space = false;
            normalized.push(ch);
        } else if matches!(ch, '\'' | '’' | '`' | '.' | '。' | '!' | '?' | '！' | '？') {
            // Drop without splitting adjacent tokens (e.g. "Don't" -> "dont").
        } else {
            pending_space = true;
        }
    }

    if normalized.is_empty() {
        folded.trim().to_owned()
    } else {
        normalized
    }
}

/// Normalized Levenshtein similarity in `[0.0, 1.0]` after [`normalize_song_name`].
pub fn similarity(a: &str, b: &str) -> f64 {
    let norm_a = normalize_song_name(a);
    let norm_b = normalize_song_name(b);
    strsim::normalized_levenshtein(&norm_a, &norm_b)
}

/// Returns `true` when `a` and `b` meet `threshold` similarity after normalization.
pub fn fuzzy_match_with_threshold(a: &str, b: &str, threshold: f64) -> bool {
    similarity(a, b) >= threshold
}

/// Returns `true` when `a` and `b` meet [`DEFAULT_SIMILARITY_THRESHOLD`] after normalization.
pub fn fuzzy_match(a: &str, b: &str) -> bool {
    fuzzy_match_with_threshold(a, b, DEFAULT_SIMILARITY_THRESHOLD)
}

#[derive(Debug, Clone)]
pub struct SongName {
    name: String,
}

impl SongName {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }

    pub fn as_str(&self) -> &str {
        &self.name
    }

    pub fn into_inner(self) -> String {
        self.name
    }

    pub fn fuzzy_eq(&self, other: &Self, threshold: f64) -> bool {
        fuzzy_match_with_threshold(&self.name, &other.name, threshold)
    }
}

impl PartialEq for SongName {
    fn eq(&self, other: &Self) -> bool {
        fuzzy_match(&self.name, &other.name)
    }
}

impl AsRef<str> for SongName {
    fn as_ref(&self) -> &str {
        &self.name
    }
}

impl fmt::Display for SongName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

impl From<String> for SongName {
    fn from(name: String) -> Self {
        Self { name }
    }
}

impl From<&str> for SongName {
    fn from(name: &str) -> Self {
        Self {
            name: name.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_unicode_case_and_punctuation() {
        assert_eq!(normalize_song_name("Don't Stop!"), "dont stop");
        assert_eq!(normalize_song_name("Dont  Stop"), "dont stop");
        assert_eq!(normalize_song_name("ＡＢＣ　１２３"), "abc 123");
        assert_eq!(normalize_song_name("ｱｲｳｴｵ"), "アイウエオ");
        assert_eq!(normalize_song_name("秒針を噛む。"), "秒針を噛む");
        assert_eq!(
            normalize_song_name("ZUTOMAYO - Study Me (Live)"),
            "zutomayo study me live"
        );
        assert_eq!(
            normalize_song_name("ZUTOMAYO: Study Me(Live)"),
            "zutomayo study me live"
        );
    }

    #[test]
    fn preserves_punctuation_only_titles() {
        assert_eq!(normalize_song_name("!!!"), "!!!");
        assert_ne!(SongName::from("!!!"), SongName::from("???"));
    }

    #[test]
    fn fuzzy_matches_minor_typos_and_rejects_different_songs() {
        assert_eq!(
            SongName::from("Obenkyou Shitoiteyo"),
            SongName::from("Obenkyo Shitoiteyo")
        );
        assert_eq!(
            SongName::from("シェードの埃は延長"),
            SongName::from("シェードの埃は延⾧")
        );
        assert_eq!(
            SongName::from("秒針を噛む。"),
            SongName::from("秒針を噛む")
        );

        assert_ne!(SongName::from("Intro"), SongName::from("Outro"));
        assert_ne!(
            SongName::from("秒針を噛む"),
            SongName::from("お勉強しといてよ")
        );
    }

    #[test]
    fn supports_custom_threshold() {
        let a = SongName::from("Track 1");
        let b = SongName::from("Track 2");
        assert!(a.fuzzy_eq(&b, 0.80));
        assert!(!a.fuzzy_eq(&b, 0.95));
    }
}
