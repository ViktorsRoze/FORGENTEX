//! Tuples, generic structs, loops over lists, and lent values in native code:
//! the C and the Zig that is generated do what the interpreter does.

use std::fs;
use std::path::{Path, PathBuf};

use crate::parser::parse_human;

/// One function, `score`, over every shape the native backends are given in
/// another form.
const PROGRAM: &str = r#"struct Pair[A, B]:
    first: A
    second: B


struct Point:
    x: i64
    y: i64


enum Shape:
    Dot
    Circle(i64)
    Rect(i64, i64)
    At(Point)


fn low_high(xs: &[i64]) -> (i64, i64):
    let low: i64 = xs[0]
    let high: i64 = xs[0]
    for x in xs:
        if x < low:
            low = x
        if x > high:
            high = x
    return (low, high)


fn area(shape: Shape) -> i64:
    match shape:
        case Shape::Dot:
            return 0
        case Shape::Circle(r):
            return 3 * r * r
        case Shape::Rect(w, h):
            return w * h
        case Shape::At(p):
            return p.x + p.y
    return 0


fn swap[A, B](pair: Pair[A, B]) -> Pair[B, A]:
    return Pair(pair.second, pair.first)


fn weight(points: &[Point], scale: &Point) -> i64:
    let total: i64 = 0
    for i, point in points:
        total += (point.x * scale.x + point.y * scale.y) * i64(i + 1)
    return total


fn move_by(point: &mut Point, dx: i64) -> void:
    point.x += dx
    point.y = point.y * 2


fn twice(point: &mut Point, count: &mut i64) -> i64:
    move_by(point, 1)
    move_by(point, 1)
    count += 1
    return point.x


fn first_even(xs: &[i64]) -> i64:
    for i, x in xs:
        if x % 2 != 0:
            continue
        return i64(i) * 100 + x
    return 0 - 1


fn settled(n: i64) -> i64:
    let half: f64 = 1 / 2
    let x: i64 = n
    if x > 0:
        let x: f64 = 7
        return i64((x / 2 + half) * 100)
    return x


export fn score(xs: &[i64], points: &[Point], seed: i64) -> i64:
    let (low, high): (i64, i64) = low_high(xs)
    let swapped: Pair[bool, i64] = swap(Pair(seed, true))
    let nested: ((i64, i64), i64) = ((low, high), 15)
    let flat: (i64, i64, i64) = (1, 2, 3)
    let bonus: i64 = 0
    if swapped.first:
        bonus = swapped.second
    let calls: i64 = 0
    let here: Pair[Point, i64] = Pair(Point(1, 1), 0)
    let moved: i64 = twice(here.first, calls) + twice(here.first, calls)
    return area(Shape::Rect(low, high)) + area(Shape::Circle(2)) + area(Shape::At(Point(5, 6))) + bonus + nested.0.1 + flat.2 + weight(points, Point(1, 10)) + moved * 1000 + here.first.y * 10 + calls + first_even(xs) + settled(seed)
"#;

const HEADER: &str = "[package]\nname = \"nat\"\nversion = \"0.1.0\"\nroot = \"src\"\n";

/// A project folder of its own, removed when the test is done with it.
struct Folder(PathBuf);

impl Folder {
    fn with(name: &str, source: &str) -> Self {
        let folder =
            std::env::temp_dir().join(format!("forgentex_shapes_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("src")).unwrap();
        fs::write(folder.join("Forgentex.toml"), HEADER).unwrap();
        fs::write(folder.join("src").join("main.fgx"), source).unwrap();
        Self(folder)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What `score` gives in the interpreter for the arguments the drivers use.
fn interpreted() -> i64 {
    let source = format!(
        "{PROGRAM}\n\nfn main() -> i64 effects [alloc]:\n    return score([3, 9, 4], [Point(1, 2), Point(3, 4)], 7)\n"
    );
    let program = parse_human(&source).unwrap();
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    let json = crate::interp::run_entry_json(&program, "main", "{}").unwrap();
    let result = json.split("\"return\": ").nth(1).unwrap();
    let digits = result.find(|ch: char| !ch.is_ascii_digit()).unwrap();
    result[..digits].parse().unwrap()
}

fn runs(program: &str, args: &[String], folder: &Path) -> String {
    let output = std::process::Command::new(program)
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap_or_else(|error| panic!("{program}: {error}"));
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{program} {args:?}\n{said}");
    said
}

/// Compile C files in `out` to a program there.
fn compile(compiler: &str, out: &Path, files: &[&str]) -> PathBuf {
    let exe = out.join(format!("drive{}", std::env::consts::EXE_SUFFIX));
    let mut argv = vec![compiler.to_string(), "-std=c11".to_string()];
    argv.extend(
        files
            .iter()
            .map(|file| out.join(file).display().to_string()),
    );
    argv.extend(["-o".to_string(), exe.display().to_string()]);
    let compiled = crate::native_build::run_with_path(&argv, Path::new(compiler).parent()).unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    exe
}

#[test]
fn the_c_does_what_the_interpreter_does() {
    let folder = Folder::with("c", PROGRAM);
    let out = folder.0.join("out");
    let built = crate::c_backend::build_c_project(&folder.0, &out).unwrap();
    let header = fs::read_to_string(&built.header).unwrap();
    // Each type once, after those it holds.
    let at = |text: &str| {
        assert_eq!(header.matches(text).count(), 1, "{text}\n{header}");
        header.find(text).unwrap()
    };
    assert!(at("typedef struct Tuple2_i64_i64 {") < at("} Shape;"));
    assert!(at("typedef struct Point {") < at("fgx_const_slice_Point;"));
    // A compiler is not on every machine; where there is one, it is asked.
    let Some(toolchain) = crate::native_build::detect_toolchain() else {
        return;
    };
    fs::write(
        out.join("drive.c"),
        "#include <stdio.h>\n#include \"nat.h\"\nint main(void) {\n    int64_t xs[] = {3, 9, 4};\n    Point ps[] = {{1, 2}, {3, 4}};\n    printf(\"%lld\", (long long)score((fgx_const_slice_i64){xs, 3}, (fgx_const_slice_Point){ps, 2}, 7));\n    return 0;\n}\n",
    )
    .unwrap();
    let exe = compile(&toolchain.name, &out, &["drive.c", "nat.c"]);
    let said = runs(&exe.display().to_string(), &[], &out);
    assert_eq!(said, interpreted().to_string());
}

#[test]
fn the_zig_does_what_the_interpreter_does() {
    let folder = Folder::with("zig", PROGRAM);
    let out = folder.0.join("out");
    crate::zig_backend::build_zig_project(&folder.0, &out).unwrap();
    let have_zig = std::process::Command::new("zig").arg("version").output();
    if !have_zig.is_ok_and(|version| version.status.success()) {
        return;
    }
    fs::write(
        out.join("drive.zig"),
        "const std = @import(\"std\");\nconst nat = @import(\"nat.zig\");\npub fn main() void {\n    const xs = [_]i64{ 3, 9, 4 };\n    const ps = [_]nat.Point{ .{ .x = 1, .y = 2 }, .{ .x = 3, .y = 4 } };\n    std.debug.print(\"{d}\", .{nat.score(&xs, &ps, 7)});\n}\n",
    )
    .unwrap();
    let args = ["run", "drive.zig"].map(str::to_string);
    assert_eq!(runs("zig", &args, &out), interpreted().to_string());
}

/// Why the C backend does not build a program, or nothing when it does.
fn refused(name: &str, source: &str) -> String {
    let folder = Folder::with(name, source);
    crate::c_backend::build_c_project(&folder.0, &folder.0.join("out"))
        .err()
        .unwrap_or_default()
}

#[test]
fn types_that_read_alike_have_names_of_their_own() {
    let source = "export struct Tuple2_i64_i64:\n    taken: bool\n\nexport fn f(a: ((i64, i64), i64), b: (i64, i64, i64)) -> i64:\n    return a.0.1 + b.2\n";
    let folder = Folder::with("names", source);
    let out = folder.0.join("out");
    let built = crate::c_backend::build_c_project(&folder.0, &out).unwrap();
    let header = fs::read_to_string(built.header).unwrap();
    for declared in [
        "typedef struct Tuple2_i64_i64 {\n    bool taken;",
        "typedef struct Tuple2_i64_i64_2 {\n    int64_t part0;",
        "typedef struct Tuple2_i64_i64_i64 {\n    Tuple2_i64_i64_2 part0;",
        "typedef struct Tuple3_i64_i64_i64 {\n    int64_t part0;",
    ] {
        assert!(header.contains(declared), "{declared}\n{header}");
    }
}

#[test]
fn a_loop_whose_body_changes_the_list_is_not_built() {
    // The loop visits the elements as they were, and a counted one would not.
    let body = |line: &str| {
        format!("fn add(xs: &mut [i64], n: i64) -> void:\n    xs[0] += n\n\nfn read(xs: &[i64]) -> i64:\n    return xs[0]\n\nexport fn f(xs: &mut [i64]) -> i64:\n    let total: i64 = 0\n    for x in xs:\n        {line}\n    return total\n")
    };
    assert_eq!(refused("reads", &body("total += x + xs[0]")), "");
    assert_eq!(refused("reads_all", &body("total += read(xs)")), "");
    for (name, line) in [("stores", "xs[1] = x"), ("lends", "add(xs, x)")] {
        assert!(refused(name, &body(line)).contains("op:for_each"), "{line}");
    }
}

/// Each integer type with its bounds.
const BOUNDS: [(&str, i128, i128); 10] = [
    ("i8", i8::MIN as i128, i8::MAX as i128),
    ("i16", i16::MIN as i128, i16::MAX as i128),
    ("i32", i32::MIN as i128, i32::MAX as i128),
    ("i64", i64::MIN as i128, i64::MAX as i128),
    ("isize", i64::MIN as i128, i64::MAX as i128),
    ("u8", 0, u8::MAX as i128),
    ("u16", 0, u16::MAX as i128),
    ("u32", 0, u32::MAX as i128),
    ("u64", 0, u64::MAX as i128),
    ("usize", 0, u64::MAX as i128),
];

/// The numbers around every bound, as an `i64` holds them.
fn near_the_bounds() -> Vec<i64> {
    let mut near = vec![0, 1, -1, i64::MIN + 1];
    for (_, low, high) in BOUNDS {
        let around = [low - 1, low, high, high + 1];
        near.extend(around.iter().filter_map(|value| i64::try_from(*value).ok()));
    }
    near.retain(|value| *value != i64::MIN);
    near.sort_unstable();
    near.dedup();
    near
}

#[test]
fn a_conversion_that_does_not_fit_stops_the_interpreter() {
    let says = |expr: &str| {
        let source = format!("fn main() -> str:\n    return f\"{{{expr}}}\"\n");
        let program = parse_human(&source).unwrap_or_else(|error| panic!("{error}\n{source}"));
        crate::interp::run_entry_json(&program, "main", "{}")
    };
    for (name, low, high) in BOUNDS {
        for value in near_the_bounds() {
            // Built from two so that no literal is judged by the checker.
            let said = says(&format!(
                "{name}(i64({}) - i64({}))",
                value.max(0),
                (-value).max(0)
            ));
            if (low..=high).contains(&i128::from(value)) {
                let said = said.unwrap();
                assert!(
                    said.contains(&format!("\"{value}\"")),
                    "{name} {value}: {said}"
                );
            } else {
                assert_eq!(
                    said.unwrap_err(),
                    format!("trap: integer_overflow: {value} does not fit {name}")
                );
            }
        }
    }
    // A float loses its fraction and then has to fit.
    assert!(says("i8(0.0 - 128.9)").unwrap().contains("\"-128\""));
    assert!(says("u8(0.0 - 0.9)").unwrap().contains("\"0\""));
    for refused in ["u8(255.0 + 1.0)", "i64(1.0e30)", "u64(0.0 - 1.0)"] {
        assert!(
            says(refused).unwrap_err().contains("does not fit"),
            "{refused}"
        );
    }
}

#[test]
fn a_conversion_that_does_not_fit_stops_the_c() {
    let mut source = String::new();
    for (name, ..) in BOUNDS {
        for (kind, from) in [("i", "i64"), ("u", "u64"), ("f", "f64")] {
            source.push_str(&format!(
                "export fn from_{kind}_{name}(v: {from}) -> {name}:\n    return {name}(v)\n\n"
            ));
        }
    }
    let folder = Folder::with("casts", &source);
    let out = folder.0.join("out");
    crate::c_backend::build_c_project(&folder.0, &out).unwrap();
    let Some(toolchain) = crate::native_build::detect_toolchain() else {
        return;
    };
    // The generated file is taken into this one with `abort` replaced, so that
    // one program can see every conversion stop.
    let mut driver = String::from("#include <stdio.h>\n#include <stdlib.h>\n#include <setjmp.h>\nstatic jmp_buf stopped;\nstatic void leap(void) { longjmp(stopped, 1); }\n#define abort leap\n#include \"nat.c\"\nint main(void) {\n");
    let mut wanted = Vec::new();
    let mut ask = |name: &str, kind: &str, given: String, fits: Option<i128>| {
        let cast = if name.starts_with('i') {
            ("%lld", "long long")
        } else {
            ("%llu", "unsigned long long")
        };
        driver.push_str(&format!(
            "  if (setjmp(stopped) == 0) printf(\"{}\\n\", ({})from_{kind}_{name}({given})); else printf(\"stopped\\n\");\n",
            cast.0, cast.1
        ));
        let answer = fits.map_or("stopped".to_string(), |value| value.to_string());
        wanted.push((format!("{name}({given} as {kind})"), answer));
    };
    for (name, low, high) in BOUNDS {
        let fits = |value: i128| Some(value).filter(|value| (low..=high).contains(value));
        for value in near_the_bounds() {
            ask(name, "i", format!("{value}LL"), fits(i128::from(value)));
        }
        for value in [
            0,
            127,
            128,
            u64::from(u32::MAX),
            i64::MAX as u64,
            1 << 63,
            u64::MAX,
        ] {
            ask(name, "u", format!("{value}ULL"), fits(i128::from(value)));
        }
        for value in [
            0.0,
            0.9,
            -0.9,
            -1.0,
            127.9,
            128.0,
            -128.9,
            -129.0,
            255.9,
            256.0,
            4294967295.5,
            4294967296.0,
            9223372036854774784.0,
            9223372036854775808.0,
            -9223372036854775808.0,
            -9223372036854777856.0,
            18446744073709549568.0,
            18446744073709551616.0,
            1e30,
            -1e30,
        ] {
            let value: f64 = value;
            ask(name, "f", format!("{value:?}"), fits(value.trunc() as i128));
        }
    }
    driver.push_str("  return 0;\n}\n");
    fs::write(out.join("drive.c"), driver).unwrap();
    let exe = compile(&toolchain.name, &out, &["drive.c"]);
    let said = runs(&exe.display().to_string(), &[], &out);
    let said = said.lines().map(str::trim).collect::<Vec<_>>();
    assert_eq!(said.len(), wanted.len());
    for (said, (asked, wanted)) in said.iter().zip(&wanted) {
        assert_eq!(said, wanted, "{asked}");
    }
}
