use fujimod_catalog_format::{NewBody, check_tree, new_body, write_tree};
use std::env;
use std::path::{Path, PathBuf};

fn main() {
    if env::args().nth(1).as_deref() == Some("new-body") {
        start_body(env::args().skip(2).collect());
        return;
    }
    let mut check = false;
    let mut root = None;
    for argument in env::args().skip(1) {
        match argument.as_str() {
            "--check" => check = true,
            "-h" | "--help" => {
                usage();
                return;
            }
            other if other.starts_with('-') => {
                eprintln!("unknown option {other}");
                usage();
                std::process::exit(2);
            }
            other => root = Some(PathBuf::from(other)),
        }
    }
    let root =
        root.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../catalog"));
    let report = if check {
        check_tree(&root)
    } else {
        write_tree(&root)
    };
    let report = match report {
        Ok(report) => report,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(2);
        }
    };
    for path in &report.changed {
        println!("{}", shown(&root, path));
    }
    for (path, problem) in &report.problems {
        eprintln!("error: {}: {problem}", shown(&root, path));
    }
    let total = report.changed.len() + report.unchanged + report.problems.len();
    if check {
        eprintln!(
            "{} of {total} records differ from the canonical form",
            report.changed.len()
        );
    } else {
        eprintln!("wrote {} of {total} records", report.changed.len());
    }
    if !report.problems.is_empty() || (check && !report.changed.is_empty()) {
        std::process::exit(1);
    }
}

fn shown(root: &Path, path: &Path) -> String {
    root.parent()
        .and_then(|base| path.strip_prefix(base).ok())
        .unwrap_or(path)
        .display()
        .to_string()
}

fn usage() {
    eprintln!(
        "usage: catalog-format [--check] [catalog-root]\n       \
         catalog-format new-body ID --soc SOC --manual-url URL --manual-title TITLE \
         --manual-page N [catalog-root]"
    );
}

/// `new-body`: write a new body's starter records.
fn start_body(arguments: Vec<String>) {
    let fail = |message: &str| -> ! {
        eprintln!("error: {message}");
        usage();
        std::process::exit(2);
    };
    let mut id = None;
    let mut root = None;
    let mut options = std::collections::BTreeMap::new();
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--soc" | "--manual-url" | "--manual-title" | "--manual-page" => {
                let value = arguments
                    .next()
                    .unwrap_or_else(|| fail(&format!("{argument} needs a value")));
                if options.insert(argument.clone(), value).is_some() {
                    fail(&format!("{argument} given twice"));
                }
            }
            other if other.starts_with('-') => fail(&format!("unknown option {other}")),
            other if id.is_none() => id = Some(other.to_owned()),
            other if root.is_none() => root = Some(PathBuf::from(other)),
            other => fail(&format!("unexpected argument {other}")),
        }
    }
    let id = id.unwrap_or_else(|| fail("new-body needs a body ID"));
    let option = |name: &str| -> String {
        options
            .get(name)
            .cloned()
            .unwrap_or_else(|| fail(&format!("new-body needs {name}")))
    };
    let manual_page = option("--manual-page")
        .parse::<u32>()
        .ok()
        .filter(|page| *page > 0)
        .unwrap_or_else(|| fail("--manual-page takes a positive page number"));
    let root =
        root.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../catalog"));
    let (soc, manual_url, manual_title) = (
        option("--soc"),
        option("--manual-url"),
        option("--manual-title"),
    );
    match new_body(
        &root,
        &NewBody {
            id: &id,
            soc: &soc,
            manual_url: &manual_url,
            manual_title: &manual_title,
            manual_page,
        },
    ) {
        Ok(written) => {
            for path in written {
                println!("{}", shown(&root, &path));
            }
        }
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(1);
        }
    }
}
