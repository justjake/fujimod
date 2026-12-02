fn main() {
    build_jpeg(std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("emscripten"));
    println!("cargo:rerun-if-changed=build.rs");
}
fn build_jpeg(wasm: bool) {
    let mut jpeg = cc::Build::new();
    jpeg.file("src/jpeg_scanlines.c").warnings(true).pic(true);
    let msvc_libjpeg = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
        && std::path::Path::new(r"C:\libjpeg-turbo64\include\jpeglib.h").is_file();
    if wasm {
        jpeg.flag("-sMAIN_MODULE=2")
            .flag("-sUSE_LIBJPEG=1")
            .flag("-fwasm-exceptions")
            .flag("-sSUPPORT_LONGJMP=wasm");
    } else if msvc_libjpeg {
        jpeg.include(r"C:\libjpeg-turbo64\include");
    } else {
        for path in pkg_config::Config::new()
            .cargo_metadata(false)
            .probe("libjpeg")
            .expect("libjpeg development library")
            .include_paths
        {
            jpeg.include(path);
        }
    }
    jpeg.compile("fujimod-jpeg-scanlines");
    if wasm {
        let archive = std::process::Command::new("emcc")
            .args([
                "-sMAIN_MODULE=2",
                "-sUSE_LIBJPEG=1",
                "--print-file-name=libjpeg.a",
            ])
            .output()
            .expect("Emscripten libjpeg archive");
        assert!(archive.status.success());
        let archive = std::path::PathBuf::from(String::from_utf8(archive.stdout).unwrap().trim());
        println!(
            "cargo:rustc-link-search=native={}",
            archive
                .parent()
                .expect("libjpeg archive directory")
                .display()
        );
        println!("cargo:rustc-link-lib=static=jpeg");
    } else if msvc_libjpeg {
        println!(r"cargo:rustc-link-search=native=C:\libjpeg-turbo64\lib");
        println!("cargo:rustc-link-lib=static=jpeg-static");
    } else {
        pkg_config::Config::new()
            .probe("libjpeg")
            .expect("libjpeg development library");
    }
    println!("cargo:rerun-if-changed=src/jpeg_scanlines.c");
}
