//! Generate into each shell's ignored build directory. Never edit the results.
use crux_core::type_generation::facet::{Config, TypeRegistry};
use fujimod_companion::Companion;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let types = TypeRegistry::new()
        .register_app::<Companion>()?
        .register_type::<fujimod_companion::CaptureFile>()?
        .register_type::<fujimod_companion::Sampling>()?
        .build()?;
    match std::env::args().nth(1).as_deref() {
        Some("swift") => types.swift(
            &Config::builder("CompanionTypes", root.join("apple/build"))
                .add_runtimes()
                .add_extensions()
                .build(),
        )?,
        Some("kotlin") => types.kotlin(
            &Config::builder(
                "com.fujimod.types",
                root.join("android/build/generated/crux"),
            )
            .add_runtimes()
            .add_extensions()
            .build(),
        )?,
        _ => return Err("expected swift or kotlin".into()),
    }
    Ok(())
}
