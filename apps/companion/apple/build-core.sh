set -eu
cd "$SRCROOT/../core"
case "$PLATFORM_NAME" in
    iphonesimulator) target=aarch64-apple-ios-sim ;;
    iphoneos) target=aarch64-apple-ios ;;
    *) exit 1 ;;
esac
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="$PWD/target"
unset SDKROOT
cargo build --locked --release --target "$target"
mkdir -p "$SRCROOT/build/$PLATFORM_NAME"
cp "$CARGO_TARGET_DIR/$target/release/libfujimod_companion.a" "$SRCROOT/build/$PLATFORM_NAME/"
