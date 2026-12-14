use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Email,
    Npwp,
    Nik,
    Card,
    Phone,
    Account,
    Term,
}

impl Kind {
    fn tag(self) -> &'static str {
        match self {
            Self::Email => "EMAIL",
            Self::Npwp => "NPWP",
            Self::Nik => "NIK",
            Self::Card => "CARD",
            Self::Phone => "PHONE",
            Self::Account => "ACCOUNT",
            Self::Term => "TERM",
        }
    }
}

/// Keeps one set of reversible placeholders for a notes generation session.
pub struct RedactionVault<'a> {
    terms: Vec<&'a str>,
    by_value: HashMap<String, String>,
    by_placeholder: HashMap<String, String>,
    reserved: HashSet<String>,
    labeled: HashMap<String, Kind>,
    counters: HashMap<Kind, usize>,
    replacements: usize,
}

impl<'a> RedactionVault<'a> {
    pub fn new(terms: &'a [String]) -> Self {
        let mut terms: Vec<_> = terms
            .iter()
            .map(|term| term.trim())
            .filter(|term| !term.is_empty())
            .collect();
        terms.sort_by_cached_key(|term| std::cmp::Reverse(term.chars().count()));
        Self {
            terms,
            by_value: HashMap::new(),
            by_placeholder: HashMap::new(),
            reserved: HashSet::new(),
            labeled: HashMap::new(),
            counters: HashMap::new(),
            replacements: 0,
        }
    }

    /// Inspect all session inputs before redacting them to reserve literal placeholders
    /// and recognize repeated values whose label appears in a different field.
    pub fn prepare<'input>(&mut self, inputs: impl IntoIterator<Item = &'input str>) {
        for input in inputs {
            self.reserve(input);
            for (start, ch) in input.char_indices() {
                if ch.is_ascii_digit()
                    && number_start(&input[..start])
                    && let Some(label) = number_label(&input[..start])
                    && let Some((len, kind)) = number(&input[start..], Some(label), &self.labeled)
                    && kind == label
                {
                    self.labeled
                        .entry(input[start..start + len].to_owned())
                        .or_insert(label);
                }
            }
        }
    }

    pub fn redact(&mut self, text: &str) -> String {
        self.redact_prefix(text, text.len()).0
    }

    pub(crate) fn redact_prefix(&mut self, text: &str, end: usize) -> (String, usize) {
        self.reserve(text);
        let mut output = String::with_capacity(end);
        let mut start = 0;
        while start < end {
            let tail = &text[start..];
            let before = &text[..start];
            let ch = tail.chars().next().unwrap();
            let previous = before.chars().next_back();
            let builtin = if ch.is_ascii_digit() || matches!(ch, '+' | '(') {
                number_start(before)
                    .then(|| {
                        npwp(tail)
                            .map(|len| (len, Kind::Npwp))
                            .or_else(|| number(tail, number_label(before), &self.labeled))
                    })
                    .flatten()
            } else {
                None
            };
            let sensitive = if email_local(ch) && !previous.is_some_and(email_local_boundary) {
                email(tail).map(|end| (end, Kind::Email)).or(builtin)
            } else {
                builtin
            };
            let sensitive = sensitive.or_else(|| {
                self.terms
                    .iter()
                    .find_map(|term| custom_term(tail, previous, term))
                    .map(|end| (end, Kind::Term))
            });
            if let Some((len, kind)) = sensitive {
                if start + len > end {
                    break;
                }
                output.push_str(self.insert(&tail[..len], kind));
                start += len;
            } else {
                output.push(ch);
                start += ch.len_utf8();
            }
        }
        (output, start)
    }

    pub fn restore(&self, text: &str) -> String {
        let mut output = String::with_capacity(text.len());
        let mut start = 0;
        for (offset, _) in text.match_indices('[') {
            if offset < start {
                continue;
            }
            let Some(len) = placeholder_len(&text[offset..]) else {
                continue;
            };
            let end = offset + len;
            if let Some(value) = self
                .by_placeholder
                .get(&text[offset..end].to_ascii_uppercase())
            {
                output.push_str(&text[start..offset]);
                output.push_str(value);
                start = end;
            }
        }
        output.push_str(&text[start..]);
        output
    }

    pub fn unique_count(&self) -> usize {
        self.by_value.len()
    }

    pub fn replacement_count(&self) -> usize {
        self.replacements
    }

    fn reserve(&mut self, text: &str) {
        for (start, _) in text.match_indices('[') {
            if let Some(len) = placeholder_len(&text[start..]) {
                self.reserved
                    .insert(text[start..start + len].to_ascii_uppercase());
            }
        }
    }

    fn insert(&mut self, value: &str, kind: Kind) -> &str {
        self.replacements += 1;
        self.by_value.entry(value.to_owned()).or_insert_with(|| {
            let counter = self.counters.entry(kind).or_default();
            loop {
                *counter += 1;
                let placeholder = format!("[{}_{counter}]", kind.tag());
                if !self.reserved.contains(&placeholder) {
                    self.by_placeholder
                        .insert(placeholder.clone(), value.to_owned());
                    break placeholder;
                }
            }
        })
    }
}

pub(crate) fn placeholder_len(text: &str) -> Option<usize> {
    let rest = text.strip_prefix('[')?;
    let letters = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
    let rest = rest[letters..].strip_prefix('_')?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    (letters > 0 && digits > 0 && rest[digits..].starts_with(']')).then_some(letters + digits + 3)
}

fn email_local(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ".!#$%&'*+-/=?^_`{|}~".contains(ch)
}

fn email_local_boundary(ch: char) -> bool {
    ch.is_alphanumeric() || email_local(ch) || ch == '@'
}

fn email(text: &str) -> Option<usize> {
    let local_end = text.chars().take_while(|&ch| email_local(ch)).count();
    let local = &text[..local_end];
    if local.is_empty() || local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return None;
    }
    let domain = text[local_end..].strip_prefix('@')?;
    let end = domain
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        .count();
    let domain_name = domain[..end].strip_suffix('.').unwrap_or(&domain[..end]);
    let (_, tld) = domain_name.rsplit_once('.')?;
    if tld.len() < 2
        || !tld.bytes().all(|b| b.is_ascii_alphabetic())
        || domain_name
            .split('.')
            .any(|part| part.is_empty() || part.starts_with('-') || part.ends_with('-'))
        || domain[end..].starts_with(|ch: char| ch.is_alphanumeric() || matches!(ch, '@' | '_'))
    {
        return None;
    }
    Some(local_end + 1 + domain_name.len())
}

fn npwp(text: &str) -> Option<usize> {
    let shape = b"00.000.000.0-000.000";
    let candidate = text.as_bytes().get(..shape.len())?;
    (candidate.iter().zip(shape).all(|(byte, pattern)| {
        if *pattern == b'0' {
            byte.is_ascii_digit()
        } else {
            byte == pattern
        }
    }) && number_end(&text[shape.len()..]))
    .then_some(shape.len())
}

fn horizontal_space(ch: char) -> bool {
    ch.is_whitespace() && ch != '\n' && ch != '\r'
}

fn ends_with_word(text: &str, word: &str) -> bool {
    let start = text.len().saturating_sub(word.len());
    text.get(start..)
        .is_some_and(|tail| tail.eq_ignore_ascii_case(word))
        && !text[..start].ends_with(word_char)
}

fn word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn number_label(before: &str) -> Option<Kind> {
    let label = before
        .trim_end_matches(horizontal_space)
        .trim_end_matches([':', '#', '.'])
        .trim_end_matches(horizontal_space);
    if ["nik", "ktp"]
        .into_iter()
        .any(|key| ends_with_word(label, key))
    {
        Some(Kind::Nik)
    } else if [
        "rekening",
        "no. rek",
        "no rek",
        "norek",
        "account number",
        "account no",
        "virtual account",
        "va",
        "iban",
    ]
    .into_iter()
    .any(|key| ends_with_word(label, key))
    {
        Some(Kind::Account)
    } else {
        None
    }
}

fn number_start(before: &str) -> bool {
    let mut chars = before.chars().rev();
    let previous = chars.next();
    if previous.is_some_and(word_char)
        || (previous.is_some_and(number_punctuation)
            && chars.next().is_some_and(|c| c.is_ascii_digit()))
    {
        return false;
    }
    let before = before
        .trim_end_matches(horizontal_space)
        .trim_end_matches('.');
    !before.ends_with(['$', '€'])
        && !["rp", "idr"]
            .into_iter()
            .any(|unit| ends_with_word(before, unit))
}

fn number_end(after: &str) -> bool {
    let mut chars = after.chars();
    let next = chars.next();
    !next.is_some_and(word_char)
        && !(next.is_some_and(number_punctuation)
            && chars.next().is_some_and(|c| c.is_ascii_digit()))
}

fn number_punctuation(ch: char) -> bool {
    matches!(ch, ':' | '/' | '.' | ',' | '-')
}

fn number(
    text: &str,
    label: Option<Kind>,
    labeled: &HashMap<String, Kind>,
) -> Option<(usize, Kind)> {
    let bytes = text.as_bytes();
    let (mut cursor, head_len, international, landline) = if text.starts_with("(021)") {
        (phone_separator(bytes, 5), 3, false, true)
    } else if bytes.first() == Some(&b'+') && matches!(bytes.get(1), Some(b'1'..=b'9')) {
        (1, 0, true, false)
    } else if bytes.first().is_some_and(u8::is_ascii_digit) {
        (0, 0, false, text.starts_with("021-"))
    } else {
        return None;
    };
    let mut digits = [0; 20];
    if head_len != 0 {
        digits[..head_len].copy_from_slice(b"021");
    }
    let mut count = head_len;
    let mut best = None;
    while let Some(&digit @ b'0'..=b'9') = bytes.get(cursor) {
        if count == digits.len() {
            break;
        }
        digits[count] = digit;
        count += 1;
        cursor += 1;
        if !bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
            let next = phone_separator(bytes, cursor);
            if number_end(&text[cursor..])
                && let Some(kind) = number_kind(
                    &text[..cursor],
                    &digits[..count],
                    label,
                    labeled,
                    international || landline,
                )
            {
                best = Some((cursor, kind));
            }
            if international
                && count <= 3
                && let Some(suffix) = text[next..].strip_prefix('(')
                && let Some((area, _)) = suffix.split_once(')')
                && (1..=4).contains(&area.len())
                && area.bytes().all(|b| b.is_ascii_digit())
            {
                digits[count..count + area.len()].copy_from_slice(area.as_bytes());
                count += area.len();
                cursor = phone_separator(bytes, next + area.len() + 2);
                continue;
            }
            cursor = next;
        }
    }
    best
}

fn phone_separator(bytes: &[u8], index: usize) -> usize {
    index + usize::from(matches!(bytes.get(index), Some(b' ' | b'-')))
}

fn number_kind(
    raw: &str,
    digits: &[u8],
    label: Option<Kind>,
    labeled: &HashMap<String, Kind>,
    explicit_phone: bool,
) -> Option<Kind> {
    let count = digits.len();
    let starts_with_digit = raw.as_bytes().first().is_some_and(u8::is_ascii_digit);
    if starts_with_digit && label == Some(Kind::Account) && (8..=20).contains(&count) {
        return Some(Kind::Account);
    }
    if let Some(&kind) = labeled.get(raw) {
        return Some(kind);
    }
    if starts_with_digit && count == 16 && label == Some(Kind::Nik) {
        return Some(Kind::Nik);
    }
    if explicit_phone {
        return (9..=15).contains(&count).then_some(Kind::Phone);
    }
    if (9..=15).contains(&count) && digits.starts_with(b"08") {
        return Some(Kind::Phone);
    }
    if (13..=19).contains(&count) && valid_card(digits) {
        return Some(Kind::Card);
    }
    (count == 16 && valid_nik(raw, digits)).then_some(Kind::Nik)
}

fn valid_nik(raw: &str, digits: &[u8]) -> bool {
    if raw.len() != 16 {
        let lengths: Vec<_> = raw.split([' ', '-']).map(str::len).collect();
        if lengths != [6, 6, 4] && lengths != [4, 4, 4, 4] {
            return false;
        }
    }
    let pair = |index: usize| (digits[index] - b'0') * 10 + digits[index + 1] - b'0';
    let day = pair(6);
    (11..=99).contains(&pair(0))
        && ((1..=31).contains(&day) || (41..=71).contains(&day))
        && (1..=12).contains(&pair(8))
}

fn valid_card(digits: &[u8]) -> bool {
    digits
        .iter()
        .rev()
        .enumerate()
        .map(|(index, digit)| {
            let mut value = u32::from(digit - b'0');
            if index % 2 == 1 {
                value *= 2;
                if value > 9 {
                    value -= 9;
                }
            }
            value
        })
        .sum::<u32>()
        .is_multiple_of(10)
        && digits.iter().any(|digit| *digit != b'0')
}

fn custom_term(text: &str, previous: Option<char>, term: &str) -> Option<usize> {
    if term.starts_with(|ch: char| ch.is_ascii_alphanumeric())
        && previous.is_some_and(|ch| ch.is_ascii_alphanumeric())
    {
        return None;
    }
    let mut candidate = text.chars();
    for expected in term.chars() {
        let actual = candidate.next()?;
        if !actual.eq_ignore_ascii_case(&expected)
            && !actual.to_lowercase().eq(expected.to_lowercase())
        {
            return None;
        }
    }
    if term.ends_with(|ch: char| ch.is_ascii_alphanumeric())
        && candidate
            .clone()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphanumeric())
    {
        return None;
    }
    Some(text.len() - candidate.as_str().len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_identifiers_in_supported_formats() {
        for (input, expected) in [
            (
                "Kontak: (dina+ops@example.co.id), atau qa@example.org.",
                "Kontak: ([EMAIL_1]), atau [EMAIL_2].",
            ),
            ("NPWP 12.345.678.9-012.345.", "NPWP [NPWP_1]."),
            ("3174054501900003", "[NIK_1]"),
            ("327301 120389 0007", "[NIK_1]"),
            ("3471-1207-0692-0004", "[NIK_1]"),
            ("KTP #1234567890123456", "KTP #[NIK_1]"),
            ("nik: 0020-8800-0000-1010", "nik: [NIK_1]"),
            ("4111111111111111", "[CARD_1]"),
            ("3782 822463 10005", "[CARD_1]"),
            ("4222-2222-22222", "[CARD_1]"),
            ("4000 0000 0000 0000 006", "[CARD_1]"),
            ("0812-3456-7890", "[PHONE_1]"),
            ("+62 812-3456-7890", "[PHONE_1]"),
            ("(021) 555-0123", "[PHONE_1]"),
            ("021-5550123", "[PHONE_1]"),
            ("+1 (415) 555-2671", "[PHONE_1]"),
            ("+44 20 7946 0958", "[PHONE_1]"),
            ("+123456789", "[PHONE_1]"),
            ("+441234567890123", "[PHONE_1]"),
        ] {
            let mut vault = RedactionVault::new(&[]);
            let masked = vault.redact(input);
            assert_eq!(masked, expected, "{input}");
            assert_eq!(vault.restore(&masked), input);
        }
    }

    #[test]
    fn recognizes_labeled_accounts_and_reuses_them_without_a_label() {
        for label in [
            "Rekening",
            "No. rek",
            "NO REK",
            "norek",
            "account number",
            "Account No.",
            "virtual account",
            "VA",
            "IBAN",
        ] {
            let account = "1234-5678 901234567890";
            let labeled = format!("{label}: {account}.");
            let mut vault = RedactionVault::new(&[]);
            vault.prepare([account, &labeled]);
            assert_eq!(vault.redact(account), "[ACCOUNT_1]");
            assert_eq!(vault.redact(&labeled), format!("{label}: [ACCOUNT_1]."));
            assert_eq!(vault.unique_count(), 1);
            assert_eq!(vault.replacement_count(), 2);
        }
        let mut vault = RedactionVault::new(&[]);
        assert_eq!(vault.redact("VA #98765432"), "VA #[ACCOUNT_1]");
        assert_eq!(vault.redact("rekening 021-5550123"), "rekening [ACCOUNT_2]");
    }

    #[test]
    fn leaves_ordinary_numbers_and_malformed_identifiers_alone() {
        for text in [
            "08:30 / 08:30:02",
            "Rp 080.000, Rp. 0812345678, IDR 081200000000",
            "2026-12-14 08:30 dan 08/12/2026",
            "17.12.2026 jam 08.30",
            "order 2345678901234567 and 9876543210",
            "total invoice 20261214083007",
            "3212019901990003 / 3212011200990009 / 1012011201900003",
            "1234567890123456 without a label",
            "12.345.678.9-012.34",
            "4000000000000003",
            "0000000000000000",
            "ref_081234567890 id4111111111111111 081234567890abc",
            "contoh@localhost, no..dots@example.com, x@sub..example.com, x@example.c",
            "brik 12345678 atau nova #98765432",
            "rekening 1234567",
            "VA 123456789012345678901",
            "+44123456",
            "+4412345678901234",
        ] {
            let mut vault = RedactionVault::new(&[]);
            assert_eq!(vault.redact(text), text);
            assert_eq!(vault.unique_count(), 0, "{text}");
        }
    }

    #[test]
    fn uses_longest_terms_with_unicode_case_and_word_boundaries() {
        let terms = [" PT ", "PT Layar", "Élan", "東京", "Á!", ""].map(str::to_owned);
        let mut vault = RedactionVault::new(&terms);
        let text = "laptop PTX PT LAYAR, PT; éLAN à 東京, xÁ!y dan PT LAYAR";
        let masked = vault.redact(text);
        assert_eq!(
            masked,
            "laptop PTX [TERM_1], [TERM_2]; [TERM_3] à [TERM_4], x[TERM_5]y dan [TERM_1]"
        );
        assert_eq!(vault.unique_count(), 5);
        assert_eq!(vault.replacement_count(), 6);
        assert_eq!(vault.restore(&masked), text);
    }

    #[test]
    fn preserves_literal_and_unknown_placeholders_and_restores_without_recursing() {
        let terms = ["name[TERM_2]".to_owned()];
        let inputs = ["name[TERM_2] 081234567890", "literal [phone_1]"];
        let mut vault = RedactionVault::new(&terms);
        vault.prepare(inputs);
        assert_eq!(vault.redact(inputs[0]), "[TERM_1] [PHONE_2]");
        assert_eq!(vault.redact(inputs[1]), inputs[1]);
        assert_eq!(
            vault.restore("[term_1] [phone_2] [PHONE_1] [PHONE_02] [PHONE_9]"),
            "name[TERM_2] 081234567890 [PHONE_1] [PHONE_02] [PHONE_9]"
        );
    }
}
