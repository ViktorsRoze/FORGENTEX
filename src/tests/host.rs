// The clock, the environment, and random numbers: `time_now_ms`,
// `time_monotonic_ns`, `env_get`, `random_int`, `random_float`, and
// `random_seed`.
//
// A plain run stays deterministic and touches nothing: the clock counts, the
// generator starts at a seed, and no environment variable is read. These are
// what an agent's program reaches for first, and what makes its runs differ.

use crate::interp::run_entry_json;
use crate::parser::parse_human;

fn report(source: &str, entry: &str) -> String {
    let program = parse_human(source).expect("source should parse");
    let diagnostics = crate::typecheck::check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    run_entry_json(&program, entry, "{\"args\": {}}").expect("run should report")
}

fn codes(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

const DICE: &str = "\
fn rolls(count: i64) -> str effects [alloc, random]:
    let out: str = \"\"
    for i: i64 in 0 .. count:
        out = out + random_int(1, 7).to_str()
    return out


fn twice() -> str effects [alloc, random]:
    let first: str = rolls(8)
    random_seed(0)
    return first + \" \" + rolls(8)


fn unit() -> bool effects [random]:
    for i: i64 in 0 .. 1000:
        let x: f64 = random_float()
        if x < 0.0 || x >= 1.0:
            return false
    return true


fn ticks() -> i64 effects [clock.read]:
    let start: i64 = time_monotonic_ns()
    let wall: i64 = time_now_ms()
    return time_monotonic_ns() - start + wall * 100
";

#[test]
fn a_plain_run_repeats_its_random_numbers() {
    let first = report(DICE, "twice");
    // Seed 0 at the start, and again after `random_seed(0)`.
    let value = first
        .split("\"return\": \"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("a string result")
        .to_string();
    let (before, after) = value.split_once(' ').unwrap();
    assert_eq!(before, after, "{first}");
    assert_eq!(before.len(), 8);
    assert!(
        before.chars().all(|ch| ('1'..='6').contains(&ch)),
        "{before}"
    );
    // The same run gives the same numbers.
    assert_eq!(report(DICE, "twice"), first);
    assert!(report(DICE, "unit").contains("\"return\": true"));
}

#[test]
fn a_plain_run_clock_counts_one_per_read() {
    // Readings 0, 1, 2: the monotonic clock moved 2, and the wall clock read 1.
    assert!(
        report(DICE, "ticks").contains("\"return\": 102"),
        "{}",
        report(DICE, "ticks")
    );
}

#[test]
fn a_plain_run_reads_no_environment_and_says_how_to_grant_one() {
    let program = parse_human(
        "fn home() -> str effects [env.read]:\n    return env_get(\"HOME\").unwrap_or(\"none\")\n",
    )
    .unwrap();
    assert!(crate::typecheck::check(&program).is_empty());
    let error = run_entry_json(&program, "home", "{\"args\": {}}").unwrap_err();
    assert!(error.contains("env_not_granted"), "{error}");
    assert!(
        error.contains("run with `--live --grant-env HOME`"),
        "{error}"
    );
}

#[test]
fn a_live_run_reads_only_what_it_was_granted() {
    use crate::interp::host::Host;
    let host = Host::live(vec!["PATH".to_string()]);
    assert!(host.env_get("PATH").unwrap().is_some());
    let refused = host.env_get("HOME").unwrap_err();
    assert!(
        refused.contains(
            "environment variable 'HOME' is not granted; run with `--live --grant-env HOME`"
        ),
        "{refused}"
    );
    // A live clock is the real one: well past the epoch.
    assert!(host.now_ms() > 1_600_000_000_000);
}

#[test]
fn a_random_range_must_hold_a_number() {
    let program =
        parse_human("fn f() -> i64 effects [random]:\n    return random_int(5, 5)\n").unwrap();
    let error = run_entry_json(&program, "f", "{\"args\": {}}").unwrap_err();
    assert!(
        error.contains("random_int needs low < high, and 5 is not below 5"),
        "{error}"
    );
}

#[test]
fn the_host_effects_are_declared() {
    assert_eq!(
        codes("fn f() -> i64:\n    random_seed(1)\n    let t: i64 = time_now_ms()\n    let e: Option[str] = env_get(\"X\")\n    return random_int(0, 2) + t\n"),
        vec![
            "undeclared_effect @function.f: effect 'clock.read' is inferred but not declared",
            "undeclared_effect @function.f: effect 'env.read' is inferred but not declared",
            "undeclared_effect @function.f: effect 'random' is inferred but not declared",
        ]
    );
}

#[test]
fn native_code_refuses_the_host_by_name() {
    let program =
        parse_human("fn roll() -> i64 effects [random]:\n    return random_int(1, 7)\n").unwrap();
    let ir = crate::backend::lower_program_to_run_ir(&program);
    let blockers = format!("{ir:?}");
    assert!(blockers.contains("intrinsic:random_int"), "{blockers}");
}
