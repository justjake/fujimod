#!/bin/sh
set -eu
cd "$(dirname "$0")"
(cd ../core && mise exec -- cargo run --locked --features facet_typegen --bin generate -- swift)
mise exec github:yonaskolb/XcodeGen@2.49.1 -- xcodegen generate
