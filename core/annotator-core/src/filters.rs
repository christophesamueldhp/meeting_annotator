use std::borrow::Cow;
use std::collections::HashMap;

/// Lowercase and split into words; punctuation becomes a separator, apostrophes are deleted
/// ("don't" = "dont"), and word-internal hyphens are kept (Indonesian reduplication).
pub fn normalize_words(text: &str) -> Vec<String> {
    let normalized = normalized_text(text);
    normalized
        .split_whitespace()
        .map(|w| w.trim_matches('-'))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

fn normalized_text(text: &str) -> String {
    let mut cleaned = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() || c == '-' {
            cleaned.push(c);
        } else if !matches!(c, '\'' | '’' | 'ʼ' | '`') {
            cleaned.push(' ');
        }
    }
    cleaned
}

const HALLUCINATIONS: &[&[&str]] = &[
    &["terima", "kasih", "telah", "menonton"],
    &["terima", "kasih", "sudah", "menonton"],
    &["terima", "kasih", "telah", "menyaksikan"],
    &["jangan", "lupa", "like", "dan", "subscribe"],
    &["sampai", "jumpa", "di", "video", "berikutnya"],
    &["thanks", "for", "watching"],
    &["thank", "you", "for", "watching"],
    &["please", "subscribe"],
    &["subscribe", "to", "my", "channel"],
];
const HALLUCINATION_PREFIXES: &[&[&str]] = &[
    &["subtitle", "by"],
    &["subtitles", "by"],
    &["subtitle", "oleh"],
    &["transcribed", "by"],
    &["captions", "by"],
];

/// True for empty output or a segment made only of known Whisper hallucinations, one after another;
/// a credit prefix ("subtitle by …") swallows the rest of the segment.
pub fn is_hallucination(text: &str) -> bool {
    covered(&normalize_words(text))
}

fn covered(mut words: &[String]) -> bool {
    while !words.is_empty() {
        let starts_with = |phrase: &[&str]| {
            words.len() >= phrase.len() && words.iter().zip(phrase).all(|(w, p)| w == p)
        };
        if HALLUCINATION_PREFIXES.iter().any(|p| starts_with(p)) {
            return true;
        }
        let Some(phrase) = HALLUCINATIONS.iter().find(|h| starts_with(h)) else {
            return false;
        };
        words = &words[phrase.len()..];
    }
    true
}

/// Trim ASR output, collapse runaway runs, and discard stock hallucinations.
pub fn clean_transcription(text: &str) -> Option<String> {
    let text = collapse_repetitions(text.trim());
    (!is_hallucination(&text)).then(|| text.into_owned())
}

fn normalize_single_token(token: &str, buf: &mut String) -> Option<(usize, usize)> {
    let start = buf.len();
    let mut finished_word = false;
    let mut in_word = false;
    let mut trailing_hyphens = 0usize;
    for c in token.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            if finished_word {
                buf.truncate(start);
                return None;
            }
            if in_word {
                for _ in 0..trailing_hyphens {
                    buf.push('-');
                }
                trailing_hyphens = 0;
            }
            in_word = true;
            buf.push(c);
        } else if c == '-' {
            if in_word {
                trailing_hyphens += 1;
            }
        } else if !matches!(c, '\'' | '’' | 'ʼ' | '`') && in_word {
            finished_word = true;
            in_word = false;
            trailing_hyphens = 0;
        }
    }
    (buf.len() > start).then_some((start, buf.len()))
}

fn collapse_repetitions(text: &str) -> Cow<'_, str> {
    let tokens: Vec<_> = text.split_whitespace().collect();
    if tokens.len() < 5 {
        return Cow::Borrowed(text);
    }
    let mut buf = String::with_capacity(text.len());
    let words: Vec<_> = tokens
        .iter()
        .map(|token| normalize_single_token(token, &mut buf))
        .collect();
    let word = |range: Option<(usize, usize)>| range.map(|(s, e)| &buf[s..e]);
    let mut output = None::<String>;
    let mut copied_until = 0;
    let base = text.as_ptr() as usize;
    let mut start = 0;
    while start < words.len() {
        let rest = &words[start..];
        let run = (1..=4).find_map(|width| {
            let minimum = if width == 1 { 5 } else { 4 };
            if rest.len() < width * minimum {
                return None;
            }
            let phrase = &rest[..width];
            if phrase.iter().any(Option::is_none)
                || width > 1 && phrase.iter().all(|w| word(*w) == word(phrase[0]))
            {
                return None;
            }
            let count = rest
                .chunks_exact(width)
                .take_while(|part| {
                    part.iter()
                        .zip(phrase)
                        .all(|(a, b)| word(*a) == word(*b))
                })
                .count();
            (count >= minimum).then_some((width, count * width))
        });
        let Some((width, consumed)) = run else {
            start += 1;
            continue;
        };
        let keep = tokens[start + width - 1];
        let last = tokens[start + consumed - 1];
        let first_end = keep.as_ptr() as usize - base + keep.len();
        let last_end = last.as_ptr() as usize - base + last.len();
        let out = output.get_or_insert_with(String::new);
        out.push_str(&text[copied_until..first_end]);
        let trailing_punct = |token: &str| {
            token
                .chars()
                .next_back()
                .filter(|c| matches!(c, '.' | '?' | '!' | ','))
        };
        if let Some(punct) = trailing_punct(last) {
            match trailing_punct(keep) {
                None => out.push(punct),
                Some(',') if punct != ',' => {
                    out.pop();
                    out.push(punct);
                }
                Some(_) => {}
            }
        }
        copied_until = last_end;
        start += consumed;
    }
    if let Some(mut out) = output {
        out.push_str(&text[copied_until..]);
        Cow::Owned(out)
    } else {
        Cow::Borrowed(text)
    }
}

fn bigrams(words: &[String]) -> impl ExactSizeIterator<Item = (&str, &str)> {
    words.windows(2).map(|w| (w[0].as_str(), w[1].as_str()))
}

/// Share of `a`'s word bigrams that also occur in `b` (multiset containment), i.e. an
/// order-aware similarity; 0.0 when `a` has fewer than two words.
pub fn bigram_containment(a: &str, b: &str) -> f64 {
    bigram_containment_words(&normalize_words(a), b)
}

pub(crate) fn bigram_containment_words(a_words: &[String], b: &str) -> f64 {
    let a = bigrams(a_words);
    let count = a.len();
    if count == 0 {
        return 0.0;
    }
    let b_words = normalize_words(b);
    let mut pool: HashMap<_, usize> = HashMap::new();
    for bg in bigrams(&b_words) {
        *pool.entry(bg).or_default() += 1;
    }
    let mut hits = 0usize;
    for bg in a {
        if let Some(n) = pool.get_mut(&bg)
            && *n > 0
        {
            *n -= 1;
            hits += 1;
        }
    }
    hits as f64 / count as f64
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
    fn segments_made_only_of_hallucination_phrases_are_detected() {
        assert!(is_hallucination(
            "Terima kasih telah menonton. Jangan lupa like dan subscribe!"
        ));
        assert!(is_hallucination(
            "thanks for watching please subscribe thanks for watching"
        ));
        assert!(is_hallucination("Thank you for watching. Subtitle by XYZ"));
        assert!(!is_hallucination(
            "Oke kita mulai rapatnya. Terima kasih telah menonton."
        ));
        assert!(!is_hallucination(
            "Terima kasih telah menonton, sekarang kita bahas anggaran"
        ));
    }

    #[test]
    fn transcript_cleaning_collapses_runaway_words_and_phrases() {
        for (raw, expected) in [
            ("Ya ya YA, ya ya lanjut.", "Ya lanjut."),
            (
                "terima kasih terima kasih terima kasih terima kasih",
                "terima kasih",
            ),
            (
                "Kita bisa. Kita bisa. Kita bisa. Kita bisa. Oke.",
                "Kita bisa. Oke.",
            ),
            ("I agree I agree I agree I agree", "I agree"),
            (
                "Let's start today Let's start today Let's start today Let's start today",
                "Let's start today",
            ),
            (
                "go ahead with it go ahead with it go ahead with it go ahead with it",
                "go ahead with it",
            ),
            ("stop stop stop stop stop and go go go go go", "stop and go"),
            ("Ya ya ya ya ya.", "Ya."),
            ("Ya ya ya ya ya?", "Ya?"),
            ("Ya ya ya ya ya!", "Ya!"),
            ("Ya ya ya ya ya, lanjut.", "Ya, lanjut."),
            ("Ya, ya, ya, ya, ya.", "Ya."),
            ("I agree I agree I agree I agree.", "I agree."),
        ] {
            assert_eq!(clean_transcription(raw).as_deref(), Some(expected), "{raw}");
        }
    }

    #[test]
    fn transcript_cleaning_preserves_natural_repeats_and_reduplication() {
        for speech in [
            "sama-sama, hati-hati, jalan-jalan, masing-masing",
            "ya ya",
            "ya ya ya ya",
            "tidak apa-apa, tidak apa-apa",
            "terima kasih terima kasih terima kasih",
            "very very unlikely",
            "No, no, and no again.",
            "thanks for watching the product demo live.",
            "we can do it we can win it we can do it we can ship it",
        ] {
            assert_eq!(clean_transcription(speech).as_deref(), Some(speech));
        }
        assert_eq!(clean_transcription(" thanks for watching "), None);
        assert_eq!(clean_transcription("  "), None);
    }

    #[test]
    fn normalize_single_token_matches_normalize_words_for_single_word_tokens() {
        for token in [
            "Ya,",
            "don't",
            "Anak-anak!",
            "--foo--",
            "a---,---",
            "a-'-b",
            "a,b",
            "a,-b",
            "---",
            "...",
            "",
        ] {
            let mut buf = String::new();
            let got = normalize_single_token(token, &mut buf).map(|(s, e)| buf[s..e].to_owned());
            let words = normalize_words(token);
            let expected = (words.len() == 1).then(|| words[0].clone());
            assert_eq!(got, expected, "{token:?}");
        }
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
