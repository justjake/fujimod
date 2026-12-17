set -eu
cd "$(dirname "$0")"
testdir=$(mktemp -d /tmp/pairing-test.XXXXXX)
trap 'rm -r "$testdir"' EXIT
{ echo 'import Foundation'; sed -n '/^private let steps = /,/^@_cdecl/{ /^@_cdecl/!p; }' Sources/ConnectionLog.swift; sed -n '/^struct ConnectionEvent/,/^}/p' Sources/ConnectionLog.swift; } >"$testdir/Event.swift"
xcrun swiftc -module-cache-path "$testdir/cache" "$testdir/Event.swift" Sources/PairingFailure.swift TestPairingAlerts.swift -o "$testdir/tests"
"$testdir/tests"
