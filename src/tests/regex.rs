// The pattern engine: what it matches, what it refuses, and that no pattern
// makes it slow.

use crate::regex::Regex;

fn first(pattern: &str, text: &str) -> Option<String> {
    let spans = Regex::new(pattern).unwrap().find_at(text, 0)?;
    let (start, end) = spans[0].unwrap();
    Some(text[start..end].to_string())
}

fn groups(pattern: &str, text: &str) -> Vec<Option<String>> {
    Regex::new(pattern)
        .unwrap()
        .find_at(text, 0)
        .unwrap()
        .into_iter()
        .map(|span| span.map(|(start, end)| text[start..end].to_string()))
        .collect()
}

#[test]
fn it_finds_what_a_pattern_says() {
    for (pattern, text, found) in [
        ("b+", "aabbbc", Some("bbb")),
        ("b+?", "aabbbc", Some("b")),
        ("a|ab", "ab", Some("a")),
        ("(?:a|ab)c", "abc", Some("abc")),
        ("^a.c$", "abc", Some("abc")),
        ("^a.c$", "xabc", None),
        ("a.c", "a\nc", None),
        ("[a-c]+", "xxabcab-", Some("abcab")),
        ("[^0-9 ]+", "12 ab3", Some("ab")),
        ("[]a]+", "x]a]", Some("]a]")),
        ("[a-]+", "x-a-", Some("-a-")),
        ("[\\d.]+", "v10.24!", Some("10.24")),
        ("\\d{2,3}", "1 12345", Some("123")),
        ("\\d{2,3}?", "1 12345", Some("12")),
        ("\\d{4}", "123 12345", Some("1234")),
        ("a{,2}", "a{,2}", Some("a{,2}")),
        ("\\bcat\\b", "concat cat", Some("cat")),
        ("\\Bcat", "cat concat", Some("cat")),
        (
            "\\w+@\\w+\\.\\w+",
            "to ana@site.lv now",
            Some("ana@site.lv"),
        ),
        ("(?i)RIGA", "in riga", Some("riga")),
        ("(?i)[a-c]+", "xABCd", Some("ABC")),
        ("(?m)^b$", "a\nb\nc", Some("b")),
        ("^b$", "a\nb\nc", None),
        ("ā+", "pāāt", Some("āā")),
        ("\\S+", "  ok ", Some("ok")),
        ("", "abc", Some("")),
        ("x*", "abc", Some("")),
        ("(a*)*b", "aab", Some("aab")),
        ("\\$\\(\\.\\)", "a$(.)", Some("$(.)")),
    ] {
        assert_eq!(
            first(pattern, text).as_deref(),
            found,
            "{pattern} in {text:?}"
        );
    }
    // The position is in the text, so an anchor does not match mid-way.
    assert_eq!(
        groups("(\\d+)-(\\d+)(x)?", "at 10-20."),
        [
            Some("10-20".into()),
            Some("10".into()),
            Some("20".into()),
            None
        ]
    );
    assert_eq!(groups("(?:(a)|b)+", "ab")[1].as_deref(), Some("a"));
}

#[test]
fn it_finds_all_and_replaces() {
    let regex = Regex::new("(\\w)(\\d)").unwrap();
    assert_eq!(regex.find_all("a1 b2 c").len(), 2);
    assert_eq!(regex.replace("a1 b2 c", "$2$1$$"), "1a$ 2b$ c");
    let starts = |pattern: &str, text: &str| {
        Regex::new(pattern)
            .unwrap()
            .find_all(text)
            .iter()
            .map(|spans| spans[0].unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(starts("x*", "axb"), [(0, 0), (1, 2), (2, 2), (3, 3)]);
    assert_eq!(starts("^a", "aa"), [(0, 1)]);
    assert_eq!(starts("", "āb"), [(0, 0), (2, 2), (3, 3)]);
}

#[test]
fn a_bad_pattern_says_what_is_wrong_and_where() {
    for (pattern, says) in [
        ("a(b", "'(' is not closed"),
        ("a)", "')' with no '('"),
        ("[a", "'[' is not closed"),
        ("*a", "nothing for '*' to repeat, at character 1"),
        ("a**", "a repeat of a repeat"),
        ("[z-a]", "z-a runs backwards"),
        ("a{3,1}", "less than its least"),
        ("a{2000}", "up to 1000"),
        ("(a{1000}){1000}", "too large"),
        ("(?=a)", "only the flags"),
        ("x(?=a)", "look-around"),
        ("\\q", "'\\q' is not known"),
        ("a\\", "escapes nothing"),
        ("(?x)a", "only the flags"),
    ] {
        let error = Regex::new(pattern).unwrap_err();
        assert!(error.contains(says), "{pattern}: {error}");
    }
    let deep = "(".repeat(5000);
    assert!(Regex::new(&deep).unwrap_err().contains("nested too deeply"));
}

#[test]
fn no_pattern_makes_it_explode() {
    // Each of these takes a backtracking engine longer than the universe has.
    let text = "a".repeat(2000);
    let started = std::time::Instant::now();
    assert_eq!(first("(a*)*b", &text), None);
    assert_eq!(first("(a|aa)+$b", &text), None);
    assert_eq!(first("(?:a?){30}a{30}", &text).unwrap().len(), 60);
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}
