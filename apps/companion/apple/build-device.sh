#!/bin/sh
# Prepare the iOS distribution scheme. Use Xcode to supply a signing team.
set -eu
cd "$(dirname "$0")"
(cd ../core && mise exec -- cargo run --locked --features facet_typegen --bin generate -- swift)
mkdir -p build/CameraArt
for camera in X70 X100T; do
    mise exec -- resvg --export-area-drawing --zoom 1.25 \
        "../../web/src/ui/camera-illustrations/$camera.generated.svg" "build/CameraArt/$camera.png"
done
SRCROOT="$PWD" PLATFORM_NAME=iphoneos CONFIGURATION=Release sh build-core.sh
mise exec -- xcodegen generate --spec device.yml
