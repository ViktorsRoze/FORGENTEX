// Dates written and read by a layout, checked against dates worked out
// elsewhere.

use crate::datetime::{format, parse};

const ISO: &str = "%Y-%m-%dT%H:%M:%S.%LZ";

#[test]
fn instants_are_written_as_the_calendar_has_them() {
    for (ms, text) in [
        (0, "1970-01-01T00:00:00.000Z"),
        (-1, "1969-12-31T23:59:59.999Z"),
        (951_782_400_000, "2000-02-29T00:00:00.000Z"),
        (1_000_000_000_000, "2001-09-09T01:46:40.000Z"),
        (4_107_542_400_000, "2100-03-01T00:00:00.000Z"),
        (-62_135_596_800_000, "0001-01-01T00:00:00.000Z"),
    ] {
        assert_eq!(format(ms, ISO).unwrap(), text);
        assert_eq!(parse(text, ISO).unwrap(), Some(ms), "{text}");
    }
    assert_eq!(
        format(1_000_000_000_000, "%A %a, %d %B (%b) %Y, day %j, %s, 100%%").unwrap(),
        "Sunday Sun, 09 September (Sep) 2001, day 252, 1000000000, 100%"
    );
}

#[test]
fn every_day_of_four_centuries_reads_back() {
    let start = parse("1900-01-01", "%Y-%m-%d").unwrap().unwrap();
    for day in 0..146_097 {
        let ms = start + day * 86_400_000;
        let text = format(ms, "%Y-%m-%d").unwrap();
        assert_eq!(parse(&text, "%Y-%m-%d").unwrap(), Some(ms), "{text}");
    }
}

#[test]
fn a_text_that_is_not_a_date_is_none_and_a_bad_layout_is_an_error() {
    let read = |text: &str, layout: &str| parse(text, layout).unwrap();
    assert_eq!(read("9 sep 2001", "%d %b %Y"), Some(999_993_600_000));
    assert_eq!(
        read("Sunday 9 September 2001", "%A %d %B %Y"),
        Some(999_993_600_000)
    );
    assert_eq!(read("1000000000", "%s"), Some(1_000_000_000_000));
    for (text, layout) in [
        ("2023-02-29", "%Y-%m-%d"),
        ("2023-13-01", "%Y-%m-%d"),
        ("2023-04-31", "%Y-%m-%d"),
        ("2023-04-30x", "%Y-%m-%d"),
        ("2023-04", "%Y-%m-%d"),
        ("24:00", "%H:%M"),
        ("ābc", "%b"),
        ("", "%Y"),
    ] {
        assert_eq!(read(text, layout), None, "{text}");
    }
    assert!(format(0, "%q").unwrap_err().contains("%q is not a field"));
    assert!(format(0, "%").unwrap_err().contains("names no field"));
    assert!(parse("x", "%q").is_err());
}
