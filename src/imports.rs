//! Following a file's `import` lines, so one file is checked, run, and tested
//! together with the modules it names.
//!
//! `import stock` is `stock.fgx` (or `stock.fgai`) and `import data.prices` is
//! `data/prices.fgx`, under the source root of the package the file belongs
//! to, or beside the file when it belongs to none. A package's dependencies
//! are looked in too. Everything an imported module declares is in scope,
//! except its `main`, its tests, and its cells. Standard modules, `core.*`,
//! are the toolchain's and need no file.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use crate::ast::{Item, Program};
use crate::diag::Diagnostic;
use crate::parser::parse_file;

/// A file and the modules it imports, joined into one program.
#[derive(Clone, Debug)]
pub struct Linked {
    /// The file's own items first, then each imported module's.
    pub program: Program,
    /// Imports that could not be followed, and names declared twice.
    pub diagnostics: Vec<Diagnostic>,
    /// The module each item that is not the file's own came from, by item id.
    origins: BTreeMap<String, String>,
}

/// Join `program`, read from `path`, with what it imports. A file that
/// imports nothing of its own is the program it was.
pub fn link(path: &Path, program: Program) -> Linked {
    let wanted = own_imports(&program);
    if wanted.is_empty() {
        return Linked {
            program,
            diagnostics: Vec::new(),
            origins: BTreeMap::new(),
        };
    }
    let roots = source_roots(path);
    let this = module_label(path, &program);
    let mut linked = Linked {
        diagnostics: Vec::new(),
        origins: BTreeMap::new(),
        program,
    };
    let mut owners = linked
        .program
        .items
        .iter()
        .filter_map(|item| Some((declared(item)?, this.clone())))
        .collect::<BTreeMap<_, _>>();
    let own_file = path.canonicalize().ok();
    let mut seen = BTreeSet::new();
    let mut queue = wanted
        .into_iter()
        .map(|name| (this.clone(), name))
        .collect::<VecDeque<_>>();
    while let Some((importer, name)) = queue.pop_front() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let standard = name
            .starts_with("std.")
            .then(|| crate::stdlib::standard_module_source(&(name.replace('.', "/") + ".fgx")));
        let file = match standard {
            Some(_) => None,
            None => module_file(&roots, &name),
        };
        if file.is_none() && standard.flatten().is_none() {
            linked.diagnostics.push(
                Diagnostic::new(
                    "unresolved_import",
                    format!("@module.{importer}.import.{name}"),
                    if standard.is_some() {
                        format!("'{importer}' imports '{name}', which is not a standard module; `fgx stdlib` lists them")
                    } else {
                        format!(
                            "'{importer}' imports '{name}', and there is no {} in {}",
                            relative_file(&name).display(),
                            roots
                                .iter()
                                .map(|root| root.display().to_string())
                                .collect::<Vec<_>>()
                                .join(" or ")
                        )
                    },
                )
                .suggest("add_module_file")
                .suggest("fix_import_name"),
            );
            continue;
        }
        // Two modules may import each other; the file itself is already here.
        if own_file.is_some() && file.as_ref().and_then(|file| file.canonicalize().ok()) == own_file
        {
            continue;
        }
        let read = match (&file, standard.flatten()) {
            (Some(file), _) => read_module(file),
            (None, source) => crate::parser::parse_human(source.unwrap_or_default()),
        };
        let module = match read {
            Ok(module) => module,
            Err(message) => {
                linked.diagnostics.push(
                    Diagnostic::new(
                        "import_not_read",
                        format!("@module.{importer}.import.{name}"),
                        message,
                    )
                    .suggest("fix_imported_module"),
                );
                continue;
            }
        };
        queue.extend(
            own_imports(&module)
                .into_iter()
                .map(|next| (name.clone(), next)),
        );
        for item in module.items {
            let brought = match &item {
                Item::Function(function) => function.name != "main",
                Item::Test(_) | Item::Cell(_) | Item::Note(_) => false,
                _ => true,
            };
            if !brought {
                continue;
            }
            let id = crate::section::item_id(&item).to_string();
            if let Some(key) = declared(&item) {
                if let Some(other) = owners.get(&key) {
                    linked.diagnostics.push(
                        Diagnostic::new(
                            "duplicate_symbol",
                            id,
                            format!(
                                "{} '{}' is declared in both '{other}' and '{name}'",
                                key.0, key.1
                            ),
                        )
                        .suggest("rename_symbol_or_split_namespace"),
                    );
                    continue;
                }
                owners.insert(key, name.clone());
            }
            linked.origins.insert(id, name.clone());
            linked.program.items.push(item);
        }
    }
    linked
}

impl Linked {
    /// What the checker finds in the file, given what it imports. A module's
    /// own problems are its own file's to list; here each such module is
    /// named once, with the first of them.
    pub fn check(&self) -> Vec<Diagnostic> {
        let mut own = self.diagnostics.clone();
        let mut blamed = BTreeSet::new();
        for found in crate::typecheck::check(&self.program) {
            let Some(module) = self.origin(&found.node) else {
                own.push(found);
                continue;
            };
            if blamed.insert(module.to_string()) {
                own.push(
                    Diagnostic::new(
                        "imported_module_invalid",
                        format!("@module.{module}"),
                        format!(
                            "the imported module '{module}' does not check: {} {}: {}",
                            found.code, found.node, found.message
                        ),
                    )
                    .suggest("fix_imported_module"),
                );
            }
        }
        own
    }

    /// The module a node is from, if it is not the file's own. A node inside
    /// an item, `@function.price.stmt2`, belongs to the item.
    fn origin(&self, node: &str) -> Option<&str> {
        let mut id = node;
        loop {
            if let Some(module) = self.origins.get(id) {
                return Some(module);
            }
            id = &id[..id.rfind('.')?];
        }
    }
}

/// The modules whose source is to be joined: files, and the `std` modules,
/// which are Forgentex source in the toolchain. The `core` modules' functions
/// are built in, and need no source.
fn own_imports(program: &Program) -> Vec<String> {
    program
        .header
        .imports
        .iter()
        .filter(|name| name.starts_with("std.") || !crate::stdlib::is_standard_module(name))
        .cloned()
        .collect()
}

/// What an item declares by name, for finding a name declared twice.
fn declared(item: &Item) -> Option<(&'static str, String)> {
    Some(match item {
        Item::Const(decl) => ("const", decl.name.clone()),
        Item::Struct(decl) => ("struct", decl.name.clone()),
        Item::Enum(decl) => ("enum", decl.name.clone()),
        Item::Trait(decl) => ("trait", decl.name.clone()),
        Item::Function(function) if function.name == "main" => return None,
        Item::Function(function) => ("function", function.name.clone()),
        Item::Capsule(capsule) => ("capsule", capsule.name.clone()),
        Item::Share(share) => ("share", share.name.clone()),
        Item::Pipeline(pipeline) => ("pipeline", pipeline.name.clone()),
        Item::Data(section) => ("data", section.name.clone()),
        Item::Blob(section) => ("blob", section.name.clone()),
        Item::TraitImpl(_) | Item::Test(_) | Item::Note(_) | Item::Cell(_) => return None,
    })
}

fn module_label(path: &Path, program: &Program) -> String {
    program.header.module.clone().unwrap_or_else(|| {
        path.file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "main".to_string())
    })
}

/// Where a file's imports are looked for: its package's source root and its
/// dependencies', or its own folder.
fn source_roots(path: &Path) -> Vec<PathBuf> {
    let folder = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let start = folder.canonicalize().unwrap_or_else(|_| folder.clone());
    let mut roots = Vec::new();
    if let Ok((_, root, manifest)) = crate::project::read_project_manifest(&start) {
        let source_root = root.join(&manifest.source_root);
        let inside = source_root
            .canonicalize()
            .is_ok_and(|source_root| start.starts_with(source_root));
        if inside {
            roots.push(source_root);
            let mut visited = BTreeSet::new();
            dependency_roots(&root, &manifest, &mut visited, &mut roots);
        }
    }
    if roots.is_empty() {
        roots.push(folder);
    }
    roots
}

fn dependency_roots(
    package_root: &Path,
    manifest: &crate::project::ProjectManifest,
    visited: &mut BTreeSet<PathBuf>,
    roots: &mut Vec<PathBuf>,
) {
    for dependency in &manifest.dependencies {
        let folder = package_root.join(&dependency.path);
        let Ok((_, root, manifest)) = crate::project::read_project_manifest(&folder) else {
            continue;
        };
        if visited.insert(root.clone()) {
            roots.push(root.join(&manifest.source_root));
            dependency_roots(&root, &manifest, visited, roots);
        }
    }
}

fn relative_file(name: &str) -> PathBuf {
    PathBuf::from(name.replace('.', "/")).with_extension("fgx")
}

fn module_file(roots: &[PathBuf], name: &str) -> Option<PathBuf> {
    // A name's parts are words, so an import never leaves the source root.
    let plain = name
        .split('.')
        .all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_alphanumeric() || ch == '_'));
    if !plain {
        return None;
    }
    let relative = name.replace('.', "/");
    roots
        .iter()
        .flat_map(|root| ["fgx", "fgai"].map(|ext| root.join(format!("{relative}.{ext}"))))
        .find(|file| file.is_file())
}

fn read_module(file: &Path) -> Result<Program, String> {
    let source = std::fs::read_to_string(file)
        .map_err(|err| format!("failed to read {}: {err}", file.display()))?;
    parse_file(file, &source).map_err(|err| format!("failed to parse {}: {err}", file.display()))
}
