use std::fmt::{self, Write};

use annotator_core::transcript::format_timestamp;
use anyhow::{Context, Result};

use crate::inbox::InboxActionItem;

const SECONDS_PER_DAY: u64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Date {
    year: u16,
    month: u8,
    day: u8,
}

impl Date {
    fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        (year > 0
            && year <= 9999
            && (1..=12).contains(&month)
            && (1..=month_length(year, month)).contains(&day))
        .then_some(Self { year, month, day })
    }

    fn from_timestamp(seconds: u64) -> Option<Self> {
        Self::from_absolute_days(days_before_year(1970) + seconds / SECONDS_PER_DAY)
    }

    fn from_absolute_days(days: u64) -> Option<Self> {
        if days >= days_before_year(10_000) {
            return None;
        }
        let mut year = (days / 366) as u16 + 1;
        while days >= days_before_year(year + 1) {
            year += 1;
        }
        let mut day = (days - days_before_year(year)) as u16 + 1;
        let mut month = 1;
        while day > u16::from(month_length(year, month)) {
            day -= u16::from(month_length(year, month));
            month += 1;
        }
        Self::new(year, month, day as u8)
    }

    fn add_days(mut self, days: u8) -> Option<Self> {
        for _ in 0..days {
            if self.day < month_length(self.year, self.month) {
                self.day += 1;
            } else if self.month < 12 {
                self.month += 1;
                self.day = 1;
            } else {
                self = Self::new(self.year + 1, 1, 1)?;
            }
        }
        Some(self)
    }

    fn weekday(self) -> u8 {
        let days_in_prior_months: u64 = (1..self.month)
            .map(|month| u64::from(month_length(self.year, month)))
            .sum();
        ((days_before_year(self.year) + days_in_prior_months + u64::from(self.day - 1)) % 7) as u8
    }

    fn on_or_after(self, weekday: u8) -> Option<Self> {
        self.add_days((weekday + 7 - self.weekday()) % 7)
    }

    fn next_workday(self) -> Option<Self> {
        let next = self.add_days(1)?;
        if next.weekday() < 5 {
            Some(next)
        } else {
            next.on_or_after(0)
        }
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}{:02}{:02}", self.year, self.month, self.day)
    }
}

fn days_before_year(year: u16) -> u64 {
    let prior = u64::from(year - 1);
    365 * prior + prior / 4 - prior / 100 + prior / 400
}

fn month_length(year: u16, month: u8) -> u8 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn month_number(month: &str) -> Option<u8> {
    Some(match month {
        "january" | "januari" => 1,
        "february" | "februari" => 2,
        "march" | "maret" => 3,
        "april" => 4,
        "may" | "mei" => 5,
        "june" | "juni" => 6,
        "july" | "juli" => 7,
        "august" | "agustus" => 8,
        "september" => 9,
        "october" | "oktober" => 10,
        "november" => 11,
        "december" | "desember" => 12,
        _ => return None,
    })
}

fn explicit_date(due: &str, reference: Date) -> Option<Date> {
    if let [first, second, third] = due.split('-').collect::<Vec<_>>().as_slice() {
        let (year, month, day) = if first.len() == 4 {
            (first, second, third)
        } else if third.len() == 4 {
            (third, second, first)
        } else {
            return None;
        };
        return Date::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
    }
    if let [day, month, year] = due.split('/').collect::<Vec<_>>().as_slice()
        && year.len() == 4
    {
        return Date::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
    }
    let words: Vec<_> = due.split_whitespace().collect();
    let (first, second, year) = match words.as_slice() {
        [first, second] => (first, second, reference.year),
        [first, second, year] if year.len() == 4 => (first, second, year.parse().ok()?),
        _ => return None,
    };
    let (month, day) = match month_number(first) {
        Some(month) => (month, second.trim_end_matches(',')),
        None => (month_number(second)?, *first),
    };
    let day = day.parse().ok()?;
    if words.len() == 3 {
        return Date::new(year, month, day);
    }
    let year = if (month, day) < (reference.month, reference.day) {
        year.checked_add(1)?
    } else {
        year
    };
    Date::new(year, month, day)
}

fn parse_due(due: &str, reference: Date) -> Option<Date> {
    let due = due.to_lowercase();
    let due = due.split_whitespace().collect::<Vec<_>>().join(" ");
    match due.as_str() {
        "hari ini" | "today" => Some(reference),
        "besok" | "tomorrow" => reference.add_days(1),
        "lusa" => reference.add_days(2),
        "minggu depan" | "next week" => reference.add_days(7 - reference.weekday()),
        "akhir minggu" | "end of week" | "eow" => reference.on_or_after(4),
        "senin" | "monday" => reference.on_or_after(0),
        "selasa" | "tuesday" => reference.on_or_after(1),
        "rabu" | "wednesday" => reference.on_or_after(2),
        "kamis" | "thursday" => reference.on_or_after(3),
        "jumat" | "jum'at" | "jum’at" | "friday" => reference.on_or_after(4),
        "sabtu" | "saturday" => reference.on_or_after(5),
        "minggu" | "sunday" => reference.on_or_after(6),
        _ => explicit_date(&due, reference),
    }
}

fn push_line(calendar: &mut String, line: &str) {
    let mut octets = 0;
    for ch in line.chars() {
        if octets + ch.len_utf8() > 75 {
            calendar.push_str("\r\n ");
            octets = 1;
        }
        calendar.push(ch);
        octets += ch.len_utf8();
    }
    calendar.push_str("\r\n");
}

fn escape_text(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                chars.next_if_eq(&'\n');
                text.push_str("\\n");
            }
            '\n' => text.push_str("\\n"),
            '\\' | ';' | ',' => {
                text.push('\\');
                text.push(ch);
            }
            ch if !ch.is_control()
                && !matches!(ch, '\u{061c}' | '\u{200b}'..='\u{200f}' |
                    '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}') =>
            {
                text.push(ch)
            }
            _ => {}
        }
    }
    text
}

fn uid(item: &InboxActionItem) -> String {
    let identity = format!(
        "{}:{}{}",
        item.meeting_id.len(),
        item.meeting_id,
        item.action_key
    );
    let hash = annotator_core::models::sha256_hex(identity.as_bytes());
    format!("{hash}@meeting-annotator.local")
}

fn date_with_offset(timestamp: u64, utc_offset_secs: i64) -> Option<Date> {
    let local_seconds = i128::from(timestamp) + i128::from(utc_offset_secs);
    let days =
        i128::from(days_before_year(1970)) + local_seconds.div_euclid(i128::from(SECONDS_PER_DAY));
    Date::from_absolute_days(u64::try_from(days).ok()?)
}

#[cfg(all(
    target_pointer_width = "64",
    any(target_os = "macos", target_os = "linux")
))]
fn local_utc_offset(timestamp: u64) -> i64 {
    use std::ffi::{c_char, c_int, c_long};
    use std::mem::MaybeUninit;

    // Darwin, glibc and musl expose the UTC offset after the nine standard tm fields.
    #[repr(C)]
    struct Tm {
        fields: [c_int; 9],
        utc_offset: c_long,
        zone: *const c_char,
    }

    unsafe extern "C" {
        fn localtime_r(time: *const c_long, result: *mut Tm) -> *mut Tm;
    }

    let Ok(time) = c_long::try_from(timestamp) else {
        return 0;
    };
    let mut result = MaybeUninit::<Tm>::uninit();
    // A non-null return from localtime_r means the supplied tm was initialized.
    unsafe {
        if localtime_r(&time, result.as_mut_ptr()).is_null() {
            0
        } else {
            result.assume_init().utc_offset
        }
    }
}

#[cfg(windows)]
fn local_utc_offset(timestamp: u64) -> i64 {
    use std::ffi::c_int;
    use std::mem::MaybeUninit;

    #[repr(C)]
    struct Tm {
        sec: c_int,
        min: c_int,
        hour: c_int,
        day: c_int,
        month: c_int,
        year: c_int,
        weekday: c_int,
        yearday: c_int,
        daylight: c_int,
    }

    unsafe extern "C" {
        fn _localtime64_s(result: *mut Tm, time: *const i64) -> c_int;
    }

    let to_offset = || {
        let time = i64::try_from(timestamp).ok()?;
        let mut result = MaybeUninit::<Tm>::uninit();
        // The UCRT fills the result only when _localtime64_s succeeds.
        let tm = unsafe {
            if _localtime64_s(result.as_mut_ptr(), &time) != 0 {
                return None;
            }
            result.assume_init()
        };
        let year = u16::try_from(tm.year.checked_add(1900)?).ok()?;
        let day = i64::try_from(days_before_year(year)).ok()? + i64::from(tm.yearday);
        let days_since_epoch = day - i64::try_from(days_before_year(1970)).ok()?;
        let local = days_since_epoch * SECONDS_PER_DAY as i64
            + i64::from(tm.hour) * 3600
            + i64::from(tm.min) * 60
            + i64::from(tm.sec);
        Some(local - time)
    };
    to_offset().unwrap_or(0)
}

#[cfg(not(any(
    windows,
    all(
        target_pointer_width = "64",
        any(target_os = "macos", target_os = "linux")
    )
)))]
fn local_utc_offset(_: u64) -> i64 {
    0
}

pub(super) fn calendar(items: &[InboxActionItem], now: u64) -> Result<String> {
    calendar_with_offset(items, now, local_utc_offset)
}

fn calendar_with_offset(
    items: &[InboxActionItem],
    now: u64,
    utc_offset: impl Fn(u64) -> i64,
) -> Result<String> {
    let utc_today = Date::from_timestamp(now).context("Calendar export date is out of range.")?;
    let today = date_with_offset(now, utc_offset(now)).unwrap_or(utc_today);
    let seconds = now % SECONDS_PER_DAY;
    let stamp = format!(
        "{utc_today}T{:02}{:02}{:02}Z",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    );
    let mut calendar = String::from(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Meeting Annotator//Action Items//EN\r\nCALSCALE:GREGORIAN\r\n",
    );
    for item in items {
        let reference =
            date_with_offset(item.created_at, utc_offset(item.created_at)).unwrap_or(today);
        let (start, end) = item
            .due
            .as_deref()
            .and_then(|due| parse_due(due, reference))
            .and_then(|start| Some((start, start.add_days(1)?)))
            .or_else(|| {
                let start = reference.next_workday()?;
                Some((start, start.add_days(1)?))
            })
            .context("Action item date is out of range.")?;
        let mut summary = item.task.clone();
        let mut description = format!("Meeting: {}", item.meeting_title);
        if let Some(assignee) = item
            .assignee
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            write!(summary, " ({assignee})")?;
            write!(description, "\nAssignee: {assignee}")?;
        }
        if let Some(due) = &item.due {
            write!(description, "\nDue note: {due}")?;
        }
        if let Some(time) = item.timestamp_s {
            write!(description, "\nTranscript: [{}]", format_timestamp(time))?;
        }
        for line in [
            "BEGIN:VEVENT",
            &format!("UID:{}", uid(item)),
            &format!("DTSTAMP:{stamp}"),
            &format!("DTSTART;VALUE=DATE:{start}"),
            &format!("DTEND;VALUE=DATE:{end}"),
            &format!("SUMMARY:{}", escape_text(&summary)),
            &format!("DESCRIPTION:{}", escape_text(&description)),
            "END:VEVENT",
        ] {
            push_line(&mut calendar, line);
        }
    }
    calendar.push_str("END:VCALENDAR\r\n");
    Ok(calendar)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: u16, month: u8, day: u8) -> Date {
        Date::new(year, month, day).unwrap()
    }

    #[test]
    fn understands_explicit_indonesian_and_english_dates() {
        let reference = date(2025, 12, 31);
        for (due, expected) in [
            ("2026-05-15", date(2026, 5, 15)),
            ("15/05/2026", date(2026, 5, 15)),
            ("15-05-2026", date(2026, 5, 15)),
            ("December 31", date(2025, 12, 31)),
            ("January 1", date(2026, 1, 1)),
            ("15 Mei 2026", date(2026, 5, 15)),
            ("15 Mei", date(2026, 5, 15)),
            ("May 15, 2026", date(2026, 5, 15)),
            ("May 15", date(2026, 5, 15)),
            ("  15  May 2026 ", date(2026, 5, 15)),
            ("15 May", date(2026, 5, 15)),
            ("29 Februari 2000", date(2000, 2, 29)),
            ("2000-02-29", date(2000, 2, 29)),
        ] {
            assert_eq!(parse_due(due, reference), Some(expected), "{due}");
        }
        for due in [
            "29/02/1900",
            "29 Februari",
            "2026-04-31",
            "00-12-2026",
            "15/13/2026",
            "TBD",
        ] {
            assert_eq!(parse_due(due, reference), None, "{due}");
        }
    }

    #[test]
    fn resolves_every_bilingual_weekday_and_relative_word() {
        let wednesday = date(2024, 2, 28);
        for (due, expected) in [
            (" today ", wednesday),
            ("hari  ini", wednesday),
            ("Besok", date(2024, 2, 29)),
            ("Tomorrow", date(2024, 2, 29)),
            ("lusa", date(2024, 3, 1)),
            ("minggu depan", date(2024, 3, 4)),
            ("next week", date(2024, 3, 4)),
            ("akhir minggu", date(2024, 3, 1)),
            ("end of week", date(2024, 3, 1)),
            ("EOW", date(2024, 3, 1)),
            ("senin", date(2024, 3, 4)),
            ("Monday", date(2024, 3, 4)),
            ("selasa", date(2024, 3, 5)),
            ("Tuesday", date(2024, 3, 5)),
            ("rabu", wednesday),
            ("Wednesday", wednesday),
            ("kamis", date(2024, 2, 29)),
            ("Thursday", date(2024, 2, 29)),
            ("Jumat", date(2024, 3, 1)),
            ("Friday", date(2024, 3, 1)),
            ("sabtu", date(2024, 3, 2)),
            ("Saturday", date(2024, 3, 2)),
            ("minggu", date(2024, 3, 3)),
            ("Sunday", date(2024, 3, 3)),
        ] {
            assert_eq!(parse_due(due, wednesday), Some(expected), "{due}");
        }
        let saturday = date(2023, 12, 30);
        assert_eq!(parse_due("next week", saturday), Some(date(2024, 1, 1)));
        assert_eq!(parse_due("lusa", saturday), Some(date(2024, 1, 1)));
        assert_eq!(parse_due("end of week", saturday), Some(date(2024, 1, 5)));
        for day in [1, 2, 3] {
            assert_eq!(date(2024, 3, day).next_workday(), Some(date(2024, 3, 4)));
        }
        assert_eq!(date(2100, 2, 28).add_days(1), Some(date(2100, 3, 1)));
    }

    #[test]
    fn unix_timestamps_round_trip_a_full_gregorian_cycle() {
        let mut expected = date(1970, 1, 1);
        for days in 0..146_097 {
            assert_eq!(Date::from_timestamp(days * SECONDS_PER_DAY), Some(expected));
            assert_eq!(expected.weekday(), ((days + 3) % 7) as u8);
            expected = expected.add_days(1).unwrap();
        }
        assert_eq!(expected, date(2370, 1, 1));
        assert_eq!(Date::from_timestamp(u64::MAX), None);
    }

    fn item() -> InboxActionItem {
        InboxActionItem {
            meeting_id: "01".into(),
            meeting_title: "Sync, sprint; planning".into(),
            created_at: 1_709_078_400,
            action_key: r#"["Review, send",0]"#.into(),
            task: format!(
                "Review, send; 🦀{}\\done\r\nsecond\rthird\u{0000}",
                "é 🦀".repeat(35)
            ),
            assignee: Some("Rina".into()),
            due: Some("besok".into()),
            completed: false,
            timestamp_s: Some(74.0),
            segment_index: Some(0),
        }
    }

    #[test]
    fn relative_due_dates_use_the_local_meeting_day_across_midnight() {
        let now = 1_709_251_200u64;
        for hours in [7, 8, 9] {
            let offset = hours * 3600;
            let one_am_local = (now + 3600).checked_add_signed(-offset).unwrap();
            assert_eq!(date_with_offset(one_am_local, 0), Some(date(2024, 2, 29)));
            assert_eq!(
                date_with_offset(one_am_local, offset),
                Some(date(2024, 3, 1))
            );
            for (due, expected) in [
                ("hari ini", "20240301"),
                ("besok", "20240302"),
                ("Jumat", "20240301"),
                ("next week", "20240304"),
            ] {
                let mut item = item();
                item.created_at = one_am_local;
                item.due = Some(due.into());
                let output = calendar_with_offset(&[item], now, |_| offset).unwrap();
                assert!(output.contains(&format!("DTSTART;VALUE=DATE:{expected}\r\n")));
                assert!(output.contains("DTSTAMP:20240301T000000Z\r\n"));
            }
        }

        assert_eq!(
            date_with_offset(now + 3600, -5 * 3600),
            Some(date(2024, 2, 29))
        );
        assert_eq!(date_with_offset(0, -5 * 3600), Some(date(1969, 12, 31)));
    }

    #[test]
    fn writes_utf8_folded_events_with_escaped_text_and_stable_unique_uids() {
        let mut items = [item(), item(), item()];
        items[1].meeting_id = "02".into();
        items[1].created_at = 1_709_251_200;
        items[1].due = Some("ask Rina, after launch".into());
        items[1].timestamp_s = None;
        items[2].action_key = r#"["Review, send",1]"#.into();
        items[2].created_at = u64::MAX;
        items[2].assignee = None;
        items[2].due = None;
        let now = 1_709_251_200 + 3723;
        let output = calendar_with_offset(&items, now, |_| 0).unwrap();
        assert!(output.starts_with(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Meeting Annotator//Action Items//EN\r\nCALSCALE:GREGORIAN\r\n"
        ));
        assert!(output.ends_with("END:VCALENDAR\r\n"));
        for line in output.split("\r\n") {
            assert!(line.len() <= 75, "{line:?}");
            assert!(!line.contains(['\n', '\r']));
        }
        assert!(output.contains("\r\n "));
        let unfolded = output.replace("\r\n ", "");
        let events: Vec<_> = unfolded.split("BEGIN:VEVENT\r\n").skip(1).collect();
        assert_eq!(events.len(), 3);
        assert!(
            events
                .iter()
                .all(|event| event.contains("DTSTAMP:20240301T010203Z\r\n"))
        );
        for (event, expected_start, expected_end) in [
            (events[0], "20240229", "20240301"),
            (events[1], "20240304", "20240305"),
            (events[2], "20240304", "20240305"),
        ] {
            assert!(event.contains(&format!("DTSTART;VALUE=DATE:{expected_start}\r\n")));
            assert!(event.contains(&format!("DTEND;VALUE=DATE:{expected_end}\r\n")));
        }
        assert!(events[0].contains(&format!(
            "SUMMARY:Review\\, send\\; 🦀{}\\\\done\\nsecond\\nthird (Rina)\r\n",
            "é 🦀".repeat(35)
        )));
        assert!(events[0].contains(
            "DESCRIPTION:Meeting: Sync\\, sprint\\; planning\\nAssignee: Rina\\nDue note: besok\\nTranscript: [01:14]\r\n"
        ));
        assert!(events[1].contains("Due note: ask Rina\\, after launch\r\n"));
        assert!(!events[1].contains("Transcript:"));
        assert!(!events[2].contains("Assignee:"));
        assert!(!events[2].contains("Due note:"));

        let uids: std::collections::HashSet<_> = unfolded
            .lines()
            .filter(|line| line.starts_with("UID:"))
            .collect();
        assert_eq!(uids.len(), 3);
        assert!(
            uids.iter()
                .all(|line| line.ends_with("@meeting-annotator.local"))
        );
        let later = calendar_with_offset(&items, now + 86400, |_| 0)
            .unwrap()
            .replace("\r\n ", "");
        assert!(
            uids.iter()
                .all(|line| later.lines().any(|candidate| candidate == *line))
        );
    }
}
