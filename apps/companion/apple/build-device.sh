#!/bin/sh
# The Companion scheme archives the app and its extension together in Release.
set -eu
cd "$(dirname "$0")"
sh generate.sh
SRCROOT="$PWD" PLATFORM_NAME=iphoneos CONFIGURATION=Release sh build-core.sh
