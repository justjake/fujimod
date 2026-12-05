#[cfg(not(feature = "jit"))]
fn main() {}

#[cfg(feature = "jit")]
fn main() {
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    if !matches!(arch.as_str(), "x86_64" | "aarch64")
        || !matches!(os.as_str(), "linux" | "macos" | "windows")
    {
        return;
    }

    assert!(
        std::path::Path::new("vendor/dynarmic/externals/fmt/CMakeLists.txt").is_file(),
        "initialize the pinned Dynarmic source and its dependencies with git submodule update --init --recursive"
    );
    let mut build = cmake::Config::new(".");
    let a64 = cfg!(feature = "a64-system");
    build.define("FUJIMOD_DYNARMIC_A64", if a64 { "ON" } else { "OFF" });
    // The Python extension links these static libraries into a shared
    // object; without position-independent code an x86-64 Linux link fails.
    build.define("CMAKE_POSITION_INDEPENDENT_CODE", "ON");
    if let Ok(boost_root) = std::env::var("BOOST_ROOT") {
        build.define("BOOST_ROOT", boost_root);
    }
    if let Ok(boost_inc) = std::env::var("Boost_INCLUDE_DIR") {
        build.define("Boost_INCLUDE_DIR", boost_inc);
    }
    if os != "windows"
        || std::process::Command::new("ninja")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        build.generator("Ninja");
    }
    let output = build
        .profile("Release")
        .build_target("dynarmic_ffi")
        .build();

    let lib_dir = output.join("build/lib");
    let release_lib_dir = lib_dir.join("Release");
    let libraries = if release_lib_dir.is_dir() {
        release_lib_dir
    } else {
        lib_dir
    };
    println!("cargo:rustc-link-search=native={}", libraries.display());
    for archive in ["dynarmic_ffi", "dynarmic", "mcl", "fmt", "Zydis", "Zycore"] {
        if libraries.join(format!("lib{archive}.a")).is_file()
            || libraries.join(format!("{archive}.lib")).is_file()
        {
            println!("cargo:rustc-link-lib=static={archive}");
        }
    }
    if os == "windows" {
        println!("cargo:rustc-link-lib=onecore");
    } else {
        println!(
            "cargo:rustc-link-lib={}",
            if os == "macos" { "c++" } else { "stdc++" }
        );
    }
    for path in ["CMakeLists.txt", "csrc", "patches", "vendor/dynarmic"] {
        println!("cargo:rerun-if-changed={path}");
    }
}
