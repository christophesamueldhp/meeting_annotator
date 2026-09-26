use std::collections::HashMap;

/// Lowercase and split into words; punctuation becomes a separator, apostrophes are deleted
/// ("don't" = "dont"), and word-internal hyphens are kept (Indonesian reduplication).
pub fn normalize_words(text: &str) -> Vec<String> {
    let mut cleaned = String::with_capacity(text.len());
    for c in text.to_lowercase().chars() {
        if c.is_alphanumeric() || c == '-' {
            cleaned.push(c);
        } else if !matches!(c, '\'' | '’' | 'ʼ' | '`') {
            cleaned.push(' ');
        }
    }
    cleaned
        .split_whitespace()
        .map(|w| w.trim_matches('-'))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

const HALLUCINATIONS: &[&str] = &[
    "terima kasih telah menonton",
    "terima kasih sudah menonton",
    "terima kasih telah menyaksikan",
    "jangan lupa like dan subscribe",
    "sampai jumpa di video berikutnya",
    "thanks for watching",
    "thank you for watching",
    "please subscribe",
    "subscribe to my channel",
];
const HALLUCINATION_PREFIXES: &[&str] = &[
    "subtitle by",
    "subtitles by",
    "subtitle oleh",
    "transcribed by",
    "captions by",
];

/// True for empty output or a segment that consists only of a known Whisper hallucination.
pub fn is_hallucination(text: &str) -> bool {
    let joined = normalize_words(text).join(" ");
    joined.is_empty()
        || HALLUCINATIONS.contains(&joined.as_str())
        || HALLUCINATION_PREFIXES.iter().any(|p| joined.starts_with(p))
}

fn bigrams(words: &[String]) -> Vec<(String, String)> {
    words
        .windows(2)
        .map(|w| (w[0].clone(), w[1].clone()))
        .collect()
}

/// Share of `a`'s word bigrams that also occur in `b` (multiset containment), i.e. an
/// order-aware similarity; 0.0 when `a` has fewer than two words.
pub fn bigram_containment(a: &str, b: &str) -> f64 {
    let a = bigrams(&normalize_words(a));
    if a.is_empty() {
        return 0.0;
    }
    let mut pool: HashMap<(String, String), usize> = HashMap::new();
    for bg in bigrams(&normalize_words(b)) {
        *pool.entry(bg).or_default() += 1;
    }
    let mut hits = 0usize;
    for bg in &a {
        if let Some(n) = pool.get_mut(bg)
            && *n > 0
        {
            *n -= 1;
            hits += 1;
        }
    }
    hits as f64 / a.len() as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_keeps_reduplication_and_drops_apostrophes() {
        assert_eq!(
            normalize_words("Anak-anak, don't STOP!"),
            vec!["anak-anak", "dont", "stop"]
        );
        assert_eq!(normalize_words("a - b"), vec!["a", "b"]);
    }

    #[test]
    fn hallucinations_are_detected_only_as_whole_segments() {
        assert!(is_hallucination("Terima kasih telah menonton!"));
        assert!(is_hallucination("Subtitle by: XYZ"));
        assert!(is_hallucination("   ...  "));
        assert!(is_hallucination(""));
        assert!(!is_hallucination("Terima kasih."));
        assert!(!is_hallucination("thanks for watching the demo today"));
    }

    #[test]
    fn bigram_containment_is_order_aware() {
        assert_eq!(bigram_containment("apa kabar", "kabar apa"), 0.0);
        assert_eq!(
            bigram_containment("halo apa kabar", "apa kabar halo apa kabar"),
            1.0
        );
        assert_eq!(bigram_containment("a", "a b"), 0.0);
        assert_eq!(bigram_containment("", "x"), 0.0);
    }
}
