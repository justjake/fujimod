#!/bin/sh
# A missing override disables uploads, including after an incremental build.
set -eu
destination="$TARGET_BUILD_DIR/$UNLOCALIZED_RESOURCES_FOLDER_PATH/Diagnostics.plist"
source_file=${COMPANION_DIAGNOSTICS_PLIST:-}
if [ -z "$source_file" ]; then
    rm -f "$destination"
    exit 0
fi
plutil -lint -s "$source_file"
mkdir -p "$(dirname "$destination")"
plutil -convert binary1 -o "$destination" "$source_file"
