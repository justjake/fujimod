fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=companion.proto");
    println!("cargo:rerun-if-env-changed=PROTOC");
    prost_build::Config::new()
        .bytes([".fujimod.sync.rec.Frame"])
        .compile_protos(&["companion.proto"], &["."])
}
