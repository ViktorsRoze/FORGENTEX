//! Dates and times as text, for `time_format` and `time_parse`: an instant is
//! milliseconds since 1970-01-01 00:00:00 UTC, and every time here is UTC.
//!
//! A layout is text with `%` fields: `%Y` year, `%m` month, `%d` day, `%H`
//! hour, `%M` minute, `%S` second, `%L` millisecond, `%a %A` weekday, `%b %B`
//! month name, `%j` day of the year, `%s` whole seconds since 1970, and `%%`.

const DAY_MS: i64 = 86_400_000;
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The date `days` after 1970-01-01, in the Gregorian calendar.
fn date_of(days: i64) -> (i64, u32, u32) {
    // Counted from 0000-03-01, so a leap day is the last of its year.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The days from 1970-01-01 to a date.
fn days_to(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_index = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in(year: i64, month: u32) -> u32 {
    match month {
        2 => 28 + u32::from(is_leap(year)),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// An instant written by a layout. An unknown field is an error.
pub fn format(ms: i64, layout: &str) -> Result<String, String> {
    let days = ms.div_euclid(DAY_MS);
    let in_day = ms.rem_euclid(DAY_MS);
    let (year, month, day) = date_of(days);
    let weekday = WEEKDAYS[(days + 4).rem_euclid(7) as usize];
    let month_name = MONTHS[month as usize - 1];
    let mut out = String::new();
    let mut chars = layout.chars();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('Y') => out.push_str(&format!("{year:04}")),
            Some('m') => out.push_str(&format!("{month:02}")),
            Some('d') => out.push_str(&format!("{day:02}")),
            Some('H') => out.push_str(&format!("{:02}", in_day / 3_600_000)),
            Some('M') => out.push_str(&format!("{:02}", in_day / 60_000 % 60)),
            Some('S') => out.push_str(&format!("{:02}", in_day / 1000 % 60)),
            Some('L') => out.push_str(&format!("{:03}", in_day % 1000)),
            Some('a') => out.push_str(&weekday[..3]),
            Some('A') => out.push_str(weekday),
            Some('b') => out.push_str(&month_name[..3]),
            Some('B') => out.push_str(month_name),
            Some('j') => out.push_str(&format!("{:03}", days - days_to(year, 1, 1) + 1)),
            Some('s') => out.push_str(&ms.div_euclid(1000).to_string()),
            Some('%') => out.push('%'),
            other => return Err(unknown_field(other)),
        }
    }
    Ok(out)
}

fn unknown_field(field: Option<char>) -> String {
    match field {
        Some(field) => format!(
            "%{field} is not a field; use %Y %m %d %H %M %S %L %a %A %b %B %j %s, or %% for a percent sign"
        ),
        None => "a '%' at the end names no field; write %% for a percent sign".to_string(),
    }
}

/// Whether a layout can be read by, whatever the text.
pub fn check_reading(layout: &str) -> Result<(), String> {
    let mut chars = layout.chars();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            match chars.next() {
                Some('j') => return Err(NOT_READ.to_string()),
                Some(field) if "YmdHMSLaAbBs%".contains(field) => {}
                other => return Err(unknown_field(other)),
            }
        }
    }
    Ok(())
}

const NOT_READ: &str = "%j is written, not read; use %m and %d";

/// The instant a text names, read by a layout; `None` if the text does not
/// fit it or names no real date. A field left out is its least: a layout with
/// no time is midnight. An unknown field is an error.
pub fn parse(text: &str, layout: &str) -> Result<Option<i64>, String> {
    check_reading(layout)?;
    let mut rest = text;
    let (mut year, mut month, mut day) = (1970, 1, 1);
    let (mut hour, mut minute, mut second, mut milli) = (0, 0, 0, 0);
    let mut whole_seconds = None;
    let mut chars = layout.chars();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            let Some(after) = rest.strip_prefix(ch) else {
                return Ok(None);
            };
            rest = after;
            continue;
        }
        let field = chars.next();
        // Each number takes the digits its layout writes, or fewer.
        let mut number = |most: usize| -> Option<i64> {
            let digits = rest
                .bytes()
                .take(most)
                .take_while(u8::is_ascii_digit)
                .count();
            let value = rest[..digits].parse().ok()?;
            rest = &rest[digits..];
            Some(value)
        };
        let read = match field {
            Some('Y') => number(4).map(|value| year = value),
            Some('m') => number(2).map(|value| month = value as u32),
            Some('d') => number(2).map(|value| day = value as u32),
            Some('H') => number(2).map(|value| hour = value),
            Some('M') => number(2).map(|value| minute = value),
            Some('S') => number(2).map(|value| second = value),
            Some('L') => number(3).map(|value| milli = value),
            Some('s') => number(15).map(|value| whole_seconds = Some(value)),
            Some('b' | 'B') => {
                let short = field == Some('b');
                MONTHS
                    .iter()
                    .position(|name| {
                        let name = if short { &name[..3] } else { name };
                        rest.get(..name.len())
                            .is_some_and(|start| start.eq_ignore_ascii_case(name))
                    })
                    .map(|index| {
                        month = index as u32 + 1;
                        rest = &rest[if short { 3 } else { MONTHS[index].len() }..];
                    })
            }
            Some('a' | 'A') => {
                let short = field == Some('a');
                WEEKDAYS
                    .iter()
                    .map(|name| if short { &name[..3] } else { *name })
                    .find(|name| {
                        rest.get(..name.len())
                            .is_some_and(|start| start.eq_ignore_ascii_case(name))
                    })
                    .map(|name| rest = &rest[name.len()..])
            }
            Some('%') => rest.strip_prefix('%').map(|after| rest = after),
            other => return Err(unknown_field(other)),
        };
        if read.is_none() {
            return Ok(None);
        }
    }
    if !rest.is_empty() {
        return Ok(None);
    }
    if let Some(seconds) = whole_seconds {
        return Ok(Some(seconds * 1000 + milli));
    }
    let real = (1..=12).contains(&month)
        && day >= 1
        && day <= days_in(year, month)
        && hour < 24
        && minute < 60
        && second < 60;
    Ok(real.then(|| {
        days_to(year, month, day) * DAY_MS + ((hour * 60 + minute) * 60 + second) * 1000 + milli
    }))
}
