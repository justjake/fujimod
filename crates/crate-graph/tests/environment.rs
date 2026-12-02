//! Library code takes its inputs from its callers, never from the process
//! environment (`AGENTS.md`, "Configuration"). An environment variable is a
//! hidden, process-wide input: it escapes run definitions, checkpoints and
//! review, and two cameras in one process cannot differ in it.
//!
//! This test finds every runtime environment read in the workspace's library
//! code: Rust `env::var`, `env::var_os`, `env::vars`, `env::vars_os` and
//! `option_env!`, and C or C++ `getenv`. Allowed without listing:
//! - command-line programs (`src/bin/`, and a crate's `src/main.rs`);
//! - Cargo build scripts (`build.rs`), which Cargo configures through the
//!   environment;
//! - tests, benches and examples.
//!
//! Reads that remain are listed in `environment.json` by file and variable,
//! with a count. A new read fails, and so does an entry that no longer
//! matches what the file reads, so the list only shrinks. Remove a variable
//! by making it an explicit option instead.
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

type Reads = BTreeMap<String, BTreeMap<String, usize>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Remaining {
    remaining: Reads,
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Calls that read the environment at run time.
const CALLS: [&str; 6] = [
    "env::var(",
    "env::var_os(",
    "env::vars(",
    "env::vars_os(",
    "option_env!(",
    "getenv(",
];

const SOURCES: [&str; 6] = ["rs", "c", "cc", "cpp", "h", "hpp"];

/// Whether a workspace-relative path is library code this rule covers.
fn covered(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    let skipped = [
        "target",
        "vendor",
        "node_modules",
        "tests",
        "benches",
        "examples",
        "bin",
    ];
    !parts.iter().any(|part| skipped.contains(part))
        && !path.ends_with("/build.rs")
        && !path.ends_with("/src/main.rs")
}

fn walk(directory: &Path, root: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if path.is_dir() {
            if covered(&format!("{relative}/")) {
                walk(&path, root, out);
            }
        } else if path
            .extension()
            .is_some_and(|extension| SOURCES.iter().any(|source| extension == *source))
            && covered(&relative)
        {
            out.push(relative);
        }
    }
}

/// The variable a read names: its string literal, or `<computed>`.
fn variable(after: &str) -> String {
    let after = after.trim_start();
    match after.strip_prefix('"') {
        Some(literal) => literal.split('"').next().unwrap_or_default().to_owned(),
        None => "<computed>".to_owned(),
    }
}

/// Every read in `text`, by variable. Line comments are ignored.
fn reads(text: &str) -> BTreeMap<String, usize> {
    let mut found = BTreeMap::new();
    for line in text.lines() {
        let code = line.split("//").next().unwrap_or_default();
        for call in CALLS {
            let mut rest = code;
            while let Some(at) = rest.find(call) {
                // `getenv(` only as its own word, not `secure_getenv(` etc.
                let word = at == 0
                    || !rest[..at]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_alphanumeric() || c == '_');
                rest = &rest[at + call.len()..];
                if call != "getenv(" || word {
                    *found.entry(variable(rest)).or_default() += 1;
                }
            }
        }
    }
    found
}

fn current() -> Reads {
    let root = workspace().canonicalize().unwrap();
    let mut files = Vec::new();
    for top in ["crates", "bindings"] {
        walk(&root.join(top), &root, &mut files);
    }
    files
        .into_iter()
        .filter_map(|file| {
            let text = std::fs::read_to_string(root.join(&file)).ok()?;
            let found = reads(&text);
            (!found.is_empty()).then_some((file, found))
        })
        .collect()
}

#[test]
fn library_code_reads_no_new_environment_variables() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("environment.json");
    let listed: Remaining =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).expect("environment.json");
    let found = current();
    let mut problems = Vec::new();
    for (file, variables) in &found {
        for (name, count) in variables {
            let allowed = listed
                .remaining
                .get(file)
                .and_then(|listed| listed.get(name))
                .copied()
                .unwrap_or(0);
            if *count > allowed {
                problems.push(format!(
                    "{file} reads {name} {count} time(s), {allowed} allowed: pass it in as an explicit option instead"
                ));
            }
        }
    }
    for (file, variables) in &listed.remaining {
        for (name, count) in variables {
            let now = found
                .get(file)
                .and_then(|found| found.get(name))
                .copied()
                .unwrap_or(0);
            if now < *count {
                problems.push(format!(
                    "{file} reads {name} {now} time(s) but environment.json allows {count}: lower or remove the entry"
                ));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "{}\n\nCurrent reads:\n{}",
        problems.join("\n"),
        serde_json::to_string_pretty(&found).unwrap()
    );
}

#[test]
fn reads_are_found_by_variable_and_comments_are_ignored() {
    let text = r#"
        let a = std::env::var("ONE");
        let b = env::var_os( "TWO" ).is_some() && std::env::var("ONE").is_ok();
        let c = std::env::var(name);
        // std::env::var("IN_A_COMMENT")
        const D: Option<&str> = option_env!("THREE");
        char *e = getenv("FOUR"); char *f = secure_getenv("FIVE");
    "#;
    let found = reads(text);
    assert_eq!(
        found,
        BTreeMap::from([
            ("<computed>".to_owned(), 1),
            ("FOUR".to_owned(), 1),
            ("ONE".to_owned(), 2),
            ("THREE".to_owned(), 1),
            ("TWO".to_owned(), 1),
        ])
    );
    assert!(covered("crates/emulator/src/board/mod.rs"));
    assert!(!covered("crates/emulator-cli/src/bin/fujimod-emulator.rs"));
    assert!(!covered("crates/remote/src/main.rs"));
    assert!(!covered("crates/emulator-cpu-dynarmic/build.rs"));
    assert!(!covered("crates/emulator/tests/boot.rs"));
    assert!(!covered(
        "crates/emulator-cpu-dynarmic/vendor/dynarmic/src/x.cpp"
    ));
}
