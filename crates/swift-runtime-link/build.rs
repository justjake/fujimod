//! Adds the Swift runtime's linker search directories on macOS: the SDK's
//! `usr/lib/swift` (runtime stubs) and the toolchain's `usr/lib/swift/macosx`
//! (static compatibility libraries). Both come from `xcrun`, which honors
//! `DEVELOPER_DIR`, `SDKROOT` and `TOOLCHAINS` the same way the `swift`
//! command apple-cf builds its bridge with does, so Xcode.app and the Command
//! Line Tools both work without environment variables.
use std::path::{Path, PathBuf};
use std::process::Command;

fn xcrun(arguments: &[&str]) -> PathBuf {
    let output = Command::new("xcrun")
        .args(arguments)
        .output()
        .unwrap_or_else(|error| panic!("xcrun {arguments:?} could not run: {error}"));
    assert!(
        output.status.success(),
        "xcrun {arguments:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path = String::from_utf8(output.stdout).expect("xcrun printed a non-UTF-8 path");
    PathBuf::from(path.trim())
}

fn search(directory: &Path) {
    assert!(
        directory.is_dir(),
        "Swift runtime directory {} does not exist",
        directory.display()
    );
    // A directory that disappears (Xcode or the Command Line Tools updated or
    // switched) reruns this script instead of linking against a stale path.
    println!("cargo:rerun-if-changed={}", directory.display());
    println!("cargo:rustc-link-search=native={}", directory.display());
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    for variable in ["DEVELOPER_DIR", "SDKROOT", "TOOLCHAINS"] {
        println!("cargo:rerun-if-env-changed={variable}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let sdk = xcrun(&["--sdk", "macosx", "--show-sdk-path"]);
    search(&sdk.join("usr/lib/swift"));
    // `<toolchain>/usr/bin/swift` → `<toolchain>/usr/lib/swift/macosx`.
    let swift = xcrun(&["--sdk", "macosx", "--find", "swift"]);
    let toolchain_usr = swift
        .parent()
        .and_then(Path::parent)
        .unwrap_or_else(|| panic!("unexpected swift path {}", swift.display()));
    search(&toolchain_usr.join("lib/swift/macosx"));
}
