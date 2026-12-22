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
    terms_by_first: HashMap<char, Vec<&'a str>>,
    by_value: HashMap<String, String>,
    by_placeholder: HashMap<String, String>,
    reserved: HashSet<String>,
    labeled: HashMap<Vec<u8>, Kind>,
    counters: HashMap<Kind, usize>,
    replacements: usize,
}

fn first_lower(ch: char) -> char {
    if ch.is_ascii() {
        ch.to_ascii_lowercase()
    } else {
        ch.to_lowercase().next().unwrap_or(ch)
    }
}

impl<'a> RedactionVault<'a> {
    pub fn new(terms: &'a [String]) -> Self {
        let mut terms: Vec<_> = terms
            .iter()
            .map(|term| term.trim())
            .filter(|term| !term.is_empty())
            .collect();
        terms.sort_by_cached_key(|term| std::cmp::Reverse(term.chars().count()));
        let mut terms_by_first: HashMap<char, Vec<&'a str>> = HashMap::new();
        for term in terms {
            if let Some(first) = term.chars().next() {
                terms_by_first
                    .entry(first_lower(first))
                    .or_default()
                    .push(term);
            }
        }
        Self {
            terms_by_first,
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
                        .entry(
                            input[start..start + len]
                                .bytes()
                                .filter(u8::is_ascii_digit)
                                .collect(),
                        )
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
            let mut label = None;
            let builtin = if ch.is_ascii_digit() || matches!(ch, '+' | '(') {
                number_start(before)
                    .then(|| {
                        label = number_label(before);
                        npwp(tail)
                            .map(|len| (len, Kind::Npwp))
                            .or_else(|| number(tail, label, &self.labeled))
                    })
                    .flatten()
            } else {
                None
            };
            let sensitive = if email_local(ch) && email_start(before) {
                email(tail).map(|end| (end, Kind::Email)).or(builtin)
            } else {
                builtin
            };
            let sensitive = sensitive.or_else(|| {
                if self.terms_by_first.is_empty() {
                    return None;
                }
                self.terms_by_first
                    .get(&first_lower(ch))?
                    .iter()
                    .find_map(|term| custom_term(tail, previous, term))
                    .map(|end| (end, Kind::Term))
            });
            if let Some((len, kind)) = sensitive {
                if start + len > end {
                    break;
                }
                if label == Some(kind) {
                    self.labeled
                        .entry(tail[..len].bytes().filter(u8::is_ascii_digit).collect())
                        .or_insert(kind);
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

    pub(crate) fn restore_stream_prefix(&self, text: &str) -> String {
        let mut output = String::with_capacity(text.len());
        let mut start = 0;
        for (offset, _) in text.match_indices('[') {
            if offset < start {
                continue;
            }
            if let Some(len) = placeholder_len(&text[offset..]) {
                let end = offset + len;
                if let Some(value) = self
                    .by_placeholder
                    .get(&text[offset..end].to_ascii_uppercase())
                {
                    output.push_str(&text[start..offset]);
                    output.push_str(value);
                    start = end;
                    continue;
                }
                output.push_str(&text[start..offset]);
                return output;
            }
            let Some(close) = text[offset + 1..].find(']') else {
                output.push_str(&text[start..offset]);
                return output;
            };
            if text[offset + 1..offset + 1 + close]
                .bytes()
                .any(|byte| byte.is_ascii_alphabetic())
            {
                output.push_str(&text[start..offset]);
                return output;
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
    ch.is_ascii_alphanumeric() || ".!#$%'+-=?^_{}~".contains(ch)
}

fn email_local_boundary(ch: char) -> bool {
    ch.is_alphanumeric() || email_local(ch) || ch == '@'
}

fn email_start(before: &str) -> bool {
    let Some(previous) = before.chars().next_back() else {
        return true;
    };
    if !email_local_boundary(previous) {
        return true;
    }
    if previous == '.' {
        let without_dots = before.trim_end_matches('.');
        let dot_count = before.len() - without_dots.len();
        return dot_count >= 3
            || !without_dots
                .chars()
                .next_back()
                .is_some_and(email_local_boundary);
    }
    false
}

fn email(text: &str) -> Option<usize> {
    let local_end = text.chars().take_while(|&ch| email_local(ch)).count();
    let local = &text[..local_end];
    if local.is_empty() || local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return None;
    }
    let domain = text[local_end..].strip_prefix('@')?;
    let mut end = domain
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        .count();
    if let Some(ellipsis) = domain[..end].find("...") {
        end = ellipsis;
    }
    let trimmed_domain = domain[..end].trim_end_matches('.');
    let (host, tld_part) = trimmed_domain.rsplit_once('.')?;
    let (tld, stripped_dash) = match tld_part.split_once('-') {
        Some((tld, _)) => (tld, true),
        None => (tld_part, false),
    };
    let domain_name = &trimmed_domain[..host.len() + 1 + tld.len()];
    let stripped_suffix = stripped_dash || domain_name.len() < end;
    if tld.len() < 2
        || !tld.bytes().all(|b| b.is_ascii_alphabetic())
        || domain_name
            .split('.')
            .any(|part| part.is_empty() || part.starts_with('-') || part.ends_with('-'))
        || (!stripped_suffix
            && domain[end..]
                .starts_with(|ch: char| ch.is_alphanumeric() || matches!(ch, '@' | '_')))
    {
        return None;
    }
    Some(local_end + 1 + domain_name.len())
}

fn npwp(text: &str) -> Option<usize> {
    legacy_npwp(text).or_else(|| {
        let body = text.strip_prefix('0')?.trim_start_matches([' ', '-']);
        Some(text.len() - body.len() + legacy_npwp(body)?)
    })
}

fn legacy_npwp(text: &str) -> Option<usize> {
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
    if ends_with_word(label, "npwp") {
        Some(Kind::Npwp)
    } else if ["nik", "ktp"]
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
    matches!(ch, '.' | '-')
}

fn number(
    text: &str,
    label: Option<Kind>,
    labeled: &HashMap<Vec<u8>, Kind>,
) -> Option<(usize, Kind)> {
    let bytes = text.as_bytes();
    let (mut cursor, area, international) =
        if let Some((area, _)) = text.strip_prefix('(').and_then(|s| s.split_once(')')) {
            if !landline_area(area.as_bytes()) {
                return None;
            }
            (
                phone_separator(bytes, area.len() + 2),
                area.as_bytes(),
                false,
            )
        } else if bytes.first() == Some(&b'+') && matches!(bytes.get(1), Some(b'1'..=b'9')) {
            (1, &[][..], true)
        } else if bytes.first().is_some_and(u8::is_ascii_digit) {
            (0, &[][..], false)
        } else {
            return None;
        };
    let landline = !area.is_empty()
        || [3, 4].into_iter().any(|len| {
            bytes.get(..len).is_some_and(landline_area)
                && matches!(bytes.get(len), Some(b' ' | b'-'))
        });
    let mut digits = [0; 20];
    digits[..area.len()].copy_from_slice(area);
    let mut count = area.len();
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
            cursor = if bytes.get(cursor) == Some(&b'.')
                && (digits[..count].starts_with(b"08")
                    || digits[..count].starts_with(b"628")
                    || (international && digits[..count].starts_with(b"62"))
                    || label == Some(Kind::Npwp)
                    || !labeled.is_empty())
            {
                cursor + 1
            } else {
                next
            };
        }
    }
    best
}

fn phone_separator(bytes: &[u8], index: usize) -> usize {
    match bytes.get(index) {
        Some(b'-') => index + 1 + usize::from(bytes.get(index + 1) == Some(&b' ')),
        Some(b' ') => {
            if bytes.get(index + 1) == Some(&b'-') {
                index + 2 + usize::from(bytes.get(index + 2) == Some(&b' '))
            } else {
                index + 1
            }
        }
        _ => index,
    }
}

fn landline_area(area: &[u8]) -> bool {
    matches!(
        area,
        b"021"
            | b"022"
            | b"024"
            | b"031"
            | b"0341"
            | b"0361"
            | b"0271"
            | b"0274"
            | b"0251"
            | b"0261"
            | b"061"
            | b"0711"
            | b"0751"
            | b"0761"
            | b"0778"
            | b"0542"
            | b"0551"
            | b"0561"
            | b"0411"
            | b"0431"
            | b"0911"
            | b"0967"
    )
}

fn number_kind(
    raw: &str,
    digits: &[u8],
    label: Option<Kind>,
    labeled: &HashMap<Vec<u8>, Kind>,
    explicit_phone: bool,
) -> Option<Kind> {
    let count = digits.len();
    let starts_with_digit = raw.as_bytes().first().is_some_and(u8::is_ascii_digit);
    if starts_with_digit && label == Some(Kind::Account) && (8..=20).contains(&count) {
        return Some(Kind::Account);
    }
    if starts_with_digit && matches!(count, 15 | 16) && label == Some(Kind::Npwp) {
        return Some(Kind::Npwp);
    }
    if let Some(&kind) = labeled.get(digits) {
        return Some(kind);
    }
    if starts_with_digit && count == 16 && label == Some(Kind::Nik) {
        return Some(Kind::Nik);
    }
    let allows_dots = digits.starts_with(b"08")
        || digits.starts_with(b"628")
        || (explicit_phone && digits.starts_with(b"62"));
    if raw.contains('.') && !allows_dots {
        return None;
    }
    if explicit_phone {
        return (9..=15).contains(&count).then_some(Kind::Phone);
    }
    if ((9..=15).contains(&count) && digits.starts_with(b"08"))
        || ((10..=15).contains(&count) && digits.starts_with(b"628"))
        || unseparated_landline(digits)
    {
        return Some(Kind::Phone);
    }
    if count == 16 && valid_nik(raw, digits) {
        return Some(Kind::Nik);
    }
    ((13..=19).contains(&count) && valid_card(digits)).then_some(Kind::Card)
}

fn unseparated_landline(digits: &[u8]) -> bool {
    (9..=11).contains(&digits.len()) && digits.get(..3).is_some_and(landline_area)
        || (10..=12).contains(&digits.len()) && digits.get(..4).is_some_and(landline_area)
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
    matches!(
        pair(0),
        11..=19 | 21 | 31..=36 | 51..=53 | 61..=65 | 71..=76 | 81..=82 | 91..=96
    ) && ((1..=31).contains(&day) || (41..=71).contains(&day))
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
            ("012.345.678.9-012.345", "[NPWP_1]"),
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
            ("(0361) 555 0123", "[PHONE_1]"),
            ("022 5550123", "[PHONE_1]"),
            ("061-5550123", "[PHONE_1]"),
            ("0812.3456.7890", "[PHONE_1]"),
            ("NPWP: 0123.4567.8901.2345", "NPWP: [NPWP_1]"),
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
    fn recognizes_labeled_values_with_different_separators_on_later_mentions() {
        let labeled = "NPWP 0123.4567.8901.2345";
        let plain = "0123456789012345";
        let mut vault = RedactionVault::new(&[]);
        vault.prepare([plain, labeled]);
        assert_eq!(vault.redact(plain), "[NPWP_1]");
        assert_eq!(vault.redact(labeled), "NPWP [NPWP_2]");
        assert_eq!(
            vault.restore("[NPWP_1] [NPWP_2]"),
            format!("{plain} 0123.4567.8901.2345")
        );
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

    #[test]
    fn stream_prefix_restores_complete_placeholders_and_withholds_unsafe_brackets() {
        let terms = ["Project Layar".to_owned()];
        let mut vault = RedactionVault::new(&terms);
        assert_eq!(
            vault.redact("Call 0812-3456-7890 for Project Layar."),
            "Call [PHONE_1] for [TERM_1]."
        );
        let full = "Call [PHONE_1] [1] for [term_1].";
        let mut previous = String::new();
        for (end, _) in full
            .char_indices()
            .skip(1)
            .chain(std::iter::once((full.len(), '\0')))
        {
            let prefix = vault.restore_stream_prefix(&full[..end]);
            assert!(
                prefix.starts_with(&previous),
                "{prefix:?} did not extend {previous:?}"
            );
            assert!(!prefix.contains("[PHONE"), "leaked placeholder: {prefix:?}");
            assert!(!prefix.contains("[term"), "leaked placeholder: {prefix:?}");
            previous = prefix;
        }
        assert_eq!(previous, "Call 0812-3456-7890 [1] for Project Layar.");
        assert_eq!(vault.restore_stream_prefix("Call [PHONE_9] now"), "Call ");
        assert_eq!(vault.restore_stream_prefix("Call [PHONE 1] now"), "Call ");
        assert_eq!(vault.restore_stream_prefix("Call [PHONE_1 now"), "Call ");
        assert_eq!(
            vault.restore_stream_prefix("Call [PHONE_1] and [REDACTED]"),
            "Call 0812-3456-7890 and "
        );
    }

    #[test]
    fn redacts_adjacent_numbers_across_delimiters_and_alphanumeric_prefixes() {
        for (input, expected) in [
            ("081234567890/081398765432", "[PHONE_1]/[PHONE_2]"),
            ("081234567890,081398765432", "[PHONE_1],[PHONE_2]"),
            ("3174054501900003,3174054501900004", "[NIK_1],[NIK_2]"),
            ("WA1:081234567890", "WA1:[PHONE_1]"),
        ] {
            let mut vault = RedactionVault::new(&[]);
            let masked = vault.redact(input);
            assert_eq!(masked, expected, "{input}");
            assert_eq!(vault.restore(&masked), input);
        }
    }

    #[test]
    fn redacts_emails_next_to_delimiters_markdown_ellipses_and_hyphen_suffixes() {
        for (input, expected) in [
            ("dina@example.org/budi@example.org", "[EMAIL_1]/[EMAIL_2]"),
            ("dina@example.org|budi@example.org", "[EMAIL_1]|[EMAIL_2]"),
            ("dina@example.org&budi@example.org", "[EMAIL_1]&[EMAIL_2]"),
            ("`dina@example.org`", "`[EMAIL_1]`"),
            ("**dina@example.org**", "**[EMAIL_1]**"),
            ("Wait...dina@example.org", "Wait...[EMAIL_1]"),
            ("...dina@example.org", "...[EMAIL_1]"),
            ("..dina@example.org", "..[EMAIL_1]"),
            ("dina@example.org...", "[EMAIL_1]..."),
            ("dina@example.org..", "[EMAIL_1].."),
            ("dina@example.org...next", "[EMAIL_1]...next"),
            ("dina@example.org-note", "[EMAIL_1]-note"),
        ] {
            let mut vault = RedactionVault::new(&[]);
            let masked = vault.redact(input);
            assert_eq!(masked, expected, "{input}");
            assert_eq!(vault.restore(&masked), input);
        }
    }

    #[test]
    fn redacts_indonesian_phone_variants_nik_precedence_and_dot_npwp_repeats() {
        for (input, expected) in [
            ("6281234567890", "[PHONE_1]"),
            ("62812-3456-7890", "[PHONE_1]"),
            ("62812.3456.7890", "[PHONE_1]"),
            ("+62.812.3456.7890", "[PHONE_1]"),
            ("0812 - 3456 - 7890", "[PHONE_1]"),
            ("0215550123", "[PHONE_1]"),
            ("03615550123", "[PHONE_1]"),
            ("3174054501900006", "[NIK_1]"),
        ] {
            let mut vault = RedactionVault::new(&[]);
            let masked = vault.redact(input);
            assert_eq!(masked, expected, "{input}");
            assert_eq!(vault.restore(&masked), input);
        }

        let labeled = "NPWP 0123.4567.8901.2345";
        let repeat = "0123.4567.8901.2345";
        let mut vault = RedactionVault::new(&[]);
        vault.prepare([repeat, labeled]);
        assert_eq!(vault.redact(repeat), "[NPWP_1]");
        assert_eq!(vault.redact(labeled), "NPWP [NPWP_1]");
        assert_eq!(vault.redact("17.12.2026"), "17.12.2026");

        let mut single_pass = RedactionVault::new(&[]);
        assert_eq!(
            single_pass.redact("NPWP 0123.4567.8901.2345 dan 0123.4567.8901.2345"),
            "NPWP [NPWP_1] dan [NPWP_1]"
        );
    }
}
