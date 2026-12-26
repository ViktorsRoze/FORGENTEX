// `import` in a single file: what `fgx check`, `run`, and `test` follow, and
// what the formatter keeps.

use std::path::PathBuf;

use crate::format::{format_agent, format_human};
use crate::imports::link;
use crate::parser::{parse_agent, parse_file, parse_human};

/// A folder of its own holding `files`, removed when it goes.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let root =
            std::env::temp_dir().join(format!("forgentex_imports_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (file, source) in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, source).unwrap();
        }
        Self(root)
    }

    fn check(&self, file: &str) -> Vec<String> {
        let path = self.0.join(file);
        let source = std::fs::read_to_string(&path).unwrap();
        link(&path, parse_file(&path, &source).unwrap())
            .check()
            .iter()
            .map(crate::diag::diagnostic_line)
            .collect()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const STOCK: &str = "import data.money\n\nstruct Item:\n    name: str\n    cents: Money\n\nfn price(item: Item) -> i64:\n    return amount(item.cents)\n\nfn main() -> i64:\n    return 7\n\ntest \"stock\":\n    expect price(Item(name: \"a\", cents: Money(cents: 1))) == 1\n";
const MONEY: &str =
    "struct Money:\n    cents: i64\n\nfn amount(money: Money) -> i64:\n    return money.cents\n";
const SHOP: &str = "import stock\n\nfn main() -> i64:\n    return price(Item(name: \"a\", cents: Money(cents: 5)))\n";

#[test]
fn a_file_is_checked_and_run_with_what_it_imports() {
    let folder = Folder::new(
        "run",
        &[
            ("shop.fgx", SHOP),
            ("stock.fgx", STOCK),
            ("data/money.fgx", MONEY),
        ],
    );
    assert!(
        folder.check("shop.fgx").is_empty(),
        "{:?}",
        folder.check("shop.fgx")
    );
    let path = folder.0.join("shop.fgx");
    let linked = link(&path, parse_human(SHOP).unwrap());
    // Its own `main`, and none of the imported module's tests.
    assert_eq!(
        linked
            .program
            .functions()
            .filter(|f| f.name == "main")
            .count(),
        1
    );
    assert_eq!(linked.program.tests().count(), 0);
    let json = crate::interp::run_entry_json(&linked.program, "main", "{}").unwrap();
    assert!(json.contains("\"return\": 5"), "{json}");
    // The run's receipt is made from the file on disk, and follows it too.
    crate::backend::generate_backend_ir(&path).expect("the file and its imports lower");
}

#[test]
fn a_package_file_finds_modules_under_its_source_root_and_its_dependencies() {
    let folder = Folder::new(
        "package",
        &[
            ("app/Forgentex.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\nroot = \"src\"\n\n[dependencies]\nlib = { path = \"../lib\" }\n"),
            ("app/src/tools/deep.fgx", "import stock\nimport data.money\n\nfn five() -> i64:\n    return price(Item(name: \"a\", cents: Money(cents: 5)))\n"),
            ("app/src/stock.fgx", STOCK),
            ("lib/Forgentex.toml", "[package]\nname = \"lib\"\nversion = \"0.1.0\"\nroot = \"src\"\n"),
            ("lib/src/data/money.fgx", MONEY),
        ],
    );
    assert!(
        folder.check("app/src/tools/deep.fgx").is_empty(),
        "{:?}",
        folder.check("app/src/tools/deep.fgx")
    );
}

#[test]
fn what_is_wrong_with_an_import_is_said_once_and_plainly() {
    let folder = Folder::new(
        "wrong",
        &[
            (
                "missing.fgx",
                "import stok\n\nfn a() -> i64:\n    return 1\n",
            ),
            (
                "outside.fgx",
                "import ..secret\n\nfn a() -> i64:\n    return 1\n",
            ),
            (
                "twice.fgx",
                "import data.money\n\nfn amount(x: i64) -> i64:\n    return x\n",
            ),
            (
                "uses_broken.fgx",
                "import broken\n\nfn a() -> i64:\n    return b()\n",
            ),
            (
                "broken.fgx",
                "fn b() -> i64:\n    return \"x\"\n\nfn c() -> i64:\n    return nope\n",
            ),
            (
                "uses_torn.fgx",
                "import torn\n\nfn a() -> i64:\n    return 1\n",
            ),
            ("torn.fgx", "fn (\n"),
            ("data/money.fgx", MONEY),
        ],
    );
    let one = |file: &str, says: &[&str]| {
        let found = folder.check(file);
        assert_eq!(found.len(), 1, "{file}: {found:?}");
        assert!(
            says.iter().all(|text| found[0].contains(text)),
            "{file}: {found:?}"
        );
    };
    one(
        "missing.fgx",
        &["unresolved_import", "'missing' imports 'stok'", "stok.fgx"],
    );
    one("outside.fgx", &["unresolved_import"]);
    one(
        "twice.fgx",
        &[
            "duplicate_symbol",
            "'amount' is declared in both 'twice' and 'data.money'",
        ],
    );
    one(
        "uses_broken.fgx",
        &[
            "imported_module_invalid @module.broken",
            "return_type_mismatch @function.b",
        ],
    );
    one("uses_torn.fgx", &["import_not_read", "torn.fgx"]);
}

#[test]
fn modules_may_import_each_other_and_core_modules_need_no_file() {
    let folder = Folder::new(
        "cycle",
        &[
            ("a.fgx", "import b\nimport core.math\n\nfn even(n: i64) -> bool:\n    if n == 0:\n        return true\n    return odd(n - 1)\n"),
            ("b.fgx", "import a\n\nfn odd(n: i64) -> bool:\n    if n == 0:\n        return false\n    return even(n - 1)\n"),
        ],
    );
    assert!(
        folder.check("a.fgx").is_empty(),
        "{:?}",
        folder.check("a.fgx")
    );
    assert!(
        folder.check("b.fgx").is_empty(),
        "{:?}",
        folder.check("b.fgx")
    );
}

#[test]
fn formatting_keeps_the_module_its_imports_and_what_it_exports() {
    let source = "module shop.stock\nimport core.io\nimport data.money\n\n@copy\npub struct Item:\n    cents: i64\n\n\nexport fn price(item: Item) -> i64:\n    return item.cents\n\n\nfn hidden() -> i64:\n    return 1\n";
    let program = parse_human(source).unwrap();
    assert_eq!(program.header.imports, ["core.io", "data.money"]);
    assert_eq!(format_human(&program), source);
    let agent = format_agent(&program);
    assert!(
        agent.starts_with("M shop.stock\nI core.io\nI data.money\n"),
        "{agent}"
    );
    assert!(
        agent.contains("\nPUB S Item") && agent.contains("\nEXPORT F price"),
        "{agent}"
    );
    let back = parse_agent(&agent).unwrap();
    assert_eq!(back.header, program.header);
    assert_eq!(format_human(&back), source);
}
