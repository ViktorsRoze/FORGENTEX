//! A value is shared until it changes, and no program can tell: whatever is
//! done to one copy is never seen in another.

use crate::interp::{run_entry_json, Entries, Env, Value};
use crate::parser::parse_human;

/// The program checks, and every `require` in its `main` holds.
fn holds(source: &str) {
    let program = parse_human(source).unwrap_or_else(|err| panic!("{err}\n{source}"));
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}\n{source}");
    run_entry_json(&program, "main", "{}").unwrap_or_else(|err| panic!("{err}\n{source}"));
}

#[test]
fn a_change_to_one_copy_is_not_seen_in_another() {
    holds(
        "\
struct Bag:
    items: Vec[i64]
    name: str


fn grown(xs: &[i64]) -> Vec[i64] effects [alloc]:
    let more: Vec[i64] = xs.to_vec()
    more.push(99)
    return more


fn rename(bag: &mut Bag) -> void effects [alloc]:
    bag.items.push(4)
    bag.name = \"new\"


fn main() -> void effects [alloc]:
    let first: Vec[i64] = [1, 2, 3]
    let second: Vec[i64] = first.clone()
    second.push(4)
    second[0] = 10
    require first == [1, 2, 3]
    require second == [10, 2, 3, 4]
    require grown(first) == [1, 2, 3, 99]
    require first.len == 3
    let bag: Bag = Bag(first.clone(), \"old\")
    let before: Bag = bag.clone()
    rename(bag)
    require bag.items == [1, 2, 3, 4] && bag.name == \"new\"
    require before.items == [1, 2, 3] && before.name == \"old\"
    require first == [1, 2, 3]
    let grid: Vec[Vec[i64]] = [first.clone(), first.clone()]
    grid[0][1] = 7
    require grid[1][1] == 2 && first[1] == 2 && grid[0][1] == 7
",
    );
}

#[test]
fn loops_and_closures_keep_what_they_started_with() {
    holds(
        "\
fn main() -> void effects [alloc]:
    let xs: Vec[i64] = [1, 2, 3]
    let seen: i64 = 0
    for x in xs:
        xs.push(x * 10)
        seen += x
    require seen == 6
    require xs == [1, 2, 3, 10, 20, 30]
    let limit: i64 = 2
    let over: Fn[i64, bool] = |x: i64| x > limit
    limit = 100
    require xs.filter(over) == [3, 10, 20, 30]
    let counts: Map[str, i64] = {\"a\": 1}
    let kept: Map[str, i64] = counts.clone()
    counts.set(\"a\", 5)
    counts.set(\"b\", 2)
    require kept.get_or(\"a\", 0) == 1 && kept.len == 1
    require counts.get_or(\"a\", 0) == 5 && counts.len == 2
",
    );
}

#[test]
fn a_function_that_is_lent_a_value_twice_over_changes_it_in_place() {
    holds(
        "\
struct Node:
    values: Vec[i64]


fn add(values: &mut Vec[i64], n: i64) -> void effects [alloc]:
    if n > 0:
        values.push(n)
        add(values, n - 1)


fn fill(node: &mut Node) -> i64 effects [alloc]:
    add(node.values, 3)
    return i64(node.values.len)


fn main() -> void effects [alloc]:
    let nodes: Vec[Node] = [Node([]), Node([7])]
    require fill(nodes[1]) == 4
    require nodes[1].values == [7, 3, 2, 1]
    require nodes[0].values.is_empty()
",
    );
}

#[test]
fn a_long_map_keeps_its_order_and_finds_its_keys() {
    let key = |n: i64| Value::String(format!("key {n}").into());
    let mut entries = Entries::default();
    for n in 0..500 {
        entries.set(key(n * 7 % 500), Value::Int(n));
    }
    assert_eq!(entries.len(), 500);
    for n in 0..500 {
        assert_eq!(entries.value(&key(n * 7 % 500)), Some(&Value::Int(n)));
    }
    assert_eq!(entries.value(&key(500)), None);
    // A key set again keeps its place.
    entries.set(key(7), Value::Int(-1));
    assert_eq!(entries[1], (key(7), Value::Int(-1)));
    assert_eq!(entries.remove(&key(7)), Some(Value::Int(-1)));
    assert_eq!(entries[1].0, key(14));
    assert!(!entries.has(&key(7)) && entries.has(&key(499)));
    assert_eq!(entries.remove(&key(7)), None);
    // Down past the point where the index stops being kept.
    for n in 0..500 {
        entries.remove(&key(n));
    }
    assert!(entries.is_empty());
    entries.set(key(1), Value::Int(1));
    assert!(entries.has(&key(1)));
}

#[test]
fn equal_keys_are_one_key_however_they_were_made() {
    holds(
        "\
enum Kind:
    Plain
    Sized(i64, str)


struct Spot:
    x: i64
    y: i64


fn main() -> void effects [alloc]:
    let spots: Map[Spot, i64] = {}
    let kinds: Map[Kind, i64] = {}
    let halves: Map[f64, i64] = {}
    for i: i64 in 0 .. 100:
        spots.set(Spot(i % 20, i % 4), i)
        kinds.set(Kind::Sized(i % 25, \"k\"), i)
        halves.set(f64(i % 30) / 2.0, i)
    require spots.len == 20 && kinds.len == 25 && halves.len == 30
    require spots.get_or(Spot(19, 3), 0) == 99
    require kinds.get_or(Kind::Sized(24, \"k\"), 0) == 99
    require !kinds.has(Kind::Plain)
    require halves.get_or(0.0 * -1.0, 7) == 90
",
    );
}

#[test]
fn a_variable_set_again_keeps_one_value() {
    let mut env = Env::new();
    assert_eq!(env.insert("a", Value::Int(1)), None);
    assert_eq!(env.insert("b", Value::Int(2)), None);
    assert_eq!(env.insert("a", Value::Int(3)), Some(Value::Int(1)));
    assert_eq!(env.len(), 2);
    assert_eq!(env.remove("a"), Some(Value::Int(3)));
    assert_eq!((env.get("a"), env.get("b")), (None, Some(&Value::Int(2))));
    let same = Env::from([("b", Value::Int(2))]);
    assert_eq!(env, same);
}
