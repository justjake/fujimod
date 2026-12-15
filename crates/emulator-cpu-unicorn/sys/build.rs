use std::{
    path::{Path, PathBuf},
    process::Command,
};

const PROFILE_GENERATE: &str = "FUJIMOD_UNICORN_GCC_PROFILE_GENERATE";
const PROFILE_USE: &str = "FUJIMOD_UNICORN_GCC_PROFILE_USE";

fn path_flag(name: &str, path: &Path) -> String {
    // CMake parses CMAKE_C_FLAGS as a command line.
    let path = path
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!("\"{name}={path}\"")
}

fn configure_gcc_profile(config: &mut cmake::Config) -> Option<PathBuf> {
    println!("cargo:rerun-if-env-changed={PROFILE_GENERATE}");
    println!("cargo:rerun-if-env-changed={PROFILE_USE}");
    let generate = std::env::var_os(PROFILE_GENERATE);
    let use_profile = std::env::var_os(PROFILE_USE);
    if generate.is_none() && use_profile.is_none() {
        return None;
    }
    let target = std::env::var("TARGET").unwrap();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux")
        || std::env::var("HOST").as_deref() != Ok(target.as_str())
    {
        return None;
    }
    // A CMake toolchain can select a different compiler from the cc crate.
    let toolchain_vars = [
        format!("CMAKE_TOOLCHAIN_FILE_{target}"),
        format!("CMAKE_TOOLCHAIN_FILE_{}", target.replace('-', "_")),
        "HOST_CMAKE_TOOLCHAIN_FILE".to_owned(),
        "CMAKE_TOOLCHAIN_FILE".to_owned(),
    ];
    if toolchain_vars
        .iter()
        .any(|key| std::env::var_os(key).is_some())
    {
        return None;
    }
    let cc = cc::Build::new();
    let compiler = cc.get_compiler();
    if !compiler.is_like_gnu()
        || !cc
            .is_flag_supported("-fprofile-prefix-path=.")
            .unwrap_or(false)
    {
        return None;
    }
    let version = compiler.to_command().arg("-dumpversion").output().ok()?;
    if !version.status.success() {
        return None;
    }
    let version = std::str::from_utf8(&version.stdout).ok()?.trim();
    let build = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("build");
    if let Some(profile) = use_profile {
        let profile = Path::new(&profile);
        println!("cargo:rerun-if-changed={}", profile.display());
        if std::fs::read_to_string(profile.join("gcc-version"))
            .ok()
            .as_deref()
            .map(str::trim)
            != Some(version)
        {
            return None;
        }
        config
            .cflag(path_flag("-fprofile-prefix-path", &build))
            .cflag(path_flag("-fprofile-use", profile))
            .cflag("-fprofile-correction")
            .cflag("-fprofile-partial-training")
            .cflag("-Wno-error=coverage-mismatch")
            .cflag("-Wno-error=missing-profile");
        return None;
    }

    let archive = compiler
        .to_command()
        .arg("-print-file-name=libgcov.a")
        .output()
        .expect("find the GCC profile runtime");
    assert!(
        archive.status.success(),
        "could not find the GCC profile runtime"
    );
    let archive = std::str::from_utf8(&archive.stdout).unwrap().trim();
    let library = Path::new(archive);
    assert!(library.is_file(), "the GCC profile runtime is missing");
    config
        .cflag(path_flag("-fprofile-prefix-path", &build))
        .cflag("-fprofile-generate=%q{FUJIMOD_UNICORN_GCOV_DIR}")
        .cflag("-fprofile-update=atomic");
    // Tell the training driver that the selected compiler emits GCC profiles.
    let generate = PathBuf::from(generate.unwrap());
    std::fs::create_dir_all(&generate).expect("create the GCC profile directory");
    std::fs::write(generate.join("gcc-version"), version).expect("write the GCC version");
    Some(library.parent().unwrap().to_owned())
}

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("emscripten") {
        let directory = std::env::var("CAMERA_UNICORN_STATIC_DIR")
            .expect("CAMERA_UNICORN_STATIC_DIR must name the Emscripten Unicorn build");
        println!("cargo:rustc-link-search=native={directory}");
        for name in [
            "unicorn",
            "arm-softmmu",
            "aarch64-softmmu",
            "unicorn-common",
        ] {
            println!("cargo:rustc-link-lib=static={name}");
            println!("cargo:rerun-if-changed={directory}/lib{name}.a");
        }
        println!("cargo:rerun-if-env-changed=CAMERA_UNICORN_STATIC_DIR");
        return;
    }
    let source = std::env::current_dir().unwrap().join("../vendor/unicorn");
    if !source.join("CMakeLists.txt").is_file() {
        panic!("the pinned Unicorn source submodule is not initialized");
    }

    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let use_legacy_archive = target_env != "msvc";
    let staged = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("unicorn-source");
    let status = Command::new(std::env::var_os("CMAKE").unwrap_or_else(|| "cmake".into()))
        .arg(format!("-DSOURCE_DIR={}", source.display()))
        .arg(format!("-DOUTPUT_DIR={}", staged.display()))
        .args(["-P", "../stage-source.cmake"])
        .status()
        .expect("stage the pinned Unicorn source");
    assert!(
        status.success(),
        "could not stage the pinned Unicorn source"
    );
    println!("cargo:rerun-if-changed=../stage-source.cmake");
    println!("cargo:rerun-if-changed=../patches/translated-code-backing.patch");
    println!("cargo:rerun-if-changed=../patches/atomic64-probe.patch");

    let mut config = cmake::Config::new(&staged);
    println!("cargo:rerun-if-changed=darwin-cache-info.cmake");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        config.define(
            "CMAKE_PROJECT_INCLUDE",
            std::env::current_dir()
                .unwrap()
                .join("darwin-cache-info.cmake"),
        );
    }
    config
        // A compiler-path change makes CMake discard its cache and rerun
        // configuration without our -D options. Start fresh so the selected
        // architectures survive toolchain changes in a reused Cargo directory.
        .configure_arg("--fresh")
        .define("BUILD_SHARED_LIBS", "OFF")
        .define(
            "UNICORN_LEGACY_STATIC_ARCHIVE",
            if use_legacy_archive { "ON" } else { "OFF" },
        )
        .define("UNICORN_ARCH", "arm;aarch64")
        .define("UNICORN_TCG_INTERPRETER", "OFF")
        .define("UNICORN_BUILD_TESTS", "OFF")
        .define("UNICORN_INSTALL", "OFF")
        .define("UNICORN_FUZZ", "OFF")
        .build_target(if use_legacy_archive {
            "unicorn_archive"
        } else {
            "unicorn"
        });
    if target_env == "msvc" {
        let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        let shim = out_dir.join("msvc_atomic_shim.h");
        std::fs::write(
            &shim,
            concat!(
                "#ifdef _MSC_VER\n",
                "#include <intrin.h>\n",
                "enum { __ATOMIC_RELAXED = 0, __ATOMIC_ACQUIRE = 2, __ATOMIC_RELEASE = 3, __ATOMIC_ACQ_REL = 4, __ATOMIC_SEQ_CST = 5 };\n",
                "static __inline unsigned long long __atomic_fetch_or(\n",
                "    volatile unsigned long long *ptr, unsigned long long val, int memorder) {\n",
                "    (void)memorder;\n",
                "    return (unsigned long long)_InterlockedOr64((volatile long long *)ptr, (long long)val);\n",
                "}\n",
                "static __inline unsigned int __atomic_exchange_n(\n",
                "    volatile void *ptr, unsigned int val, int memorder) {\n",
                "    (void)memorder;\n",
                "    return (unsigned int)_InterlockedExchange((volatile long *)ptr, (long)val);\n",
                "}\n",
                "static __inline void __atomic_store_n(\n",
                "    volatile void *ptr, unsigned int val, int memorder) {\n",
                "    (void)memorder;\n",
                "    _InterlockedExchange((volatile long *)ptr, (long)val);\n",
                "}\n",
                "static __inline unsigned int __atomic_load_n(\n",
                "    const volatile void *ptr, int memorder) {\n",
                "    (void)memorder;\n",
                "    unsigned int v = *(const volatile unsigned int *)ptr;\n",
                "    _ReadWriteBarrier();\n",
                "    return v;\n",
                "}\n",
                "#endif\n",
            ),
        )
        .expect("write MSVC atomic shim");
        config.cflag(format!(
            "/FI{}",
            shim.display().to_string().replace('\\', "/")
        ));
    }
    let gcov = configure_gcc_profile(&mut config);
    let output = config.build();
    let cache = std::fs::read_to_string(output.join("build/CMakeCache.txt"))
        .expect("read configured Unicorn architecture");
    assert!(
        cache.lines().any(|line| {
            line.starts_with("UNICORN_ARCH:")
                && line
                    .split_once('=')
                    .is_some_and(|(_, value)| value == "arm;aarch64")
        }),
        "Unicorn must be configured for ARM and AArch64"
    );

    let build_dir = output.join("build");
    println!("cargo:rustc-link-search=native={}", build_dir.display());
    if target_env == "msvc" {
        for subdir in ["Release", "Debug", "RelWithDebInfo", "MinSizeRel"] {
            let candidate = build_dir.join(subdir);
            if candidate.is_dir() {
                println!("cargo:rustc-link-search=native={}", candidate.display());
            }
        }
        println!("cargo:rustc-link-lib=static=unicorn");
        println!("cargo:rustc-link-lib=static=arm-softmmu");
        println!("cargo:rustc-link-lib=static=aarch64-softmmu");
        println!("cargo:rustc-link-lib=static=unicorn-common");
    } else {
        println!("cargo:rustc-link-lib=static=unicorn");
    }
    if let Some(directory) = gcov {
        println!("cargo:rustc-link-search=native={}", directory.display());
        println!("cargo:rustc-link-lib=static=gcov");
    }
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env != "msvc" {
        println!("cargo:rustc-link-lib=m");
        println!("cargo:rustc-link-lib=pthread");
    }
    // GCC lowers Unicorn's 16-byte atomics to libatomic calls on Linux.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-lib=atomic");
    }
    println!("cargo:rerun-if-changed=../vendor/unicorn");
}
