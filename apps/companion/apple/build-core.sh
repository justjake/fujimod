set -eu
cd "$SRCROOT/../core"
case "$PLATFORM_NAME" in
    iphonesimulator) target=aarch64-apple-ios-sim ;;
    iphoneos) target=aarch64-apple-ios ;;
    macosx) target=aarch64-apple-darwin ;;
    *) exit 1 ;;
esac
export PATH="$HOME/.local/bin:/opt/homebrew/bin:$PATH"
export CARGO_TARGET_DIR="$PWD/target"
unset SDKROOT
mise exec -- cargo build --locked --release --target "$target"
mkdir -p "$SRCROOT/build/$PLATFORM_NAME"
cp "$CARGO_TARGET_DIR/$target/release/libfujimod_companion.a" "$SRCROOT/build/$PLATFORM_NAME/"
