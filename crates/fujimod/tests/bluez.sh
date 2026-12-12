#!/bin/sh
# Run against a private D-Bus daemon and a simulated BlueZ service.
set -eu
scanner=${1:?pass the path to the camera_ble example}
exec dbus-run-session -- sh -eu -s -- "$scanner" <<'SESSION'
export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
work=$(mktemp -d)
python3 -m dbusmock --session -t bluez5 >"$work/log" 2>&1 &
service=$!
trap 'kill "$service" 2>/dev/null || true; rm -rf "$work"' EXIT
gdbus wait --session --timeout 5 org.bluez
call() {
    path=$1 method=$2
    shift 2
    gdbus call --session --dest org.bluez --object-path "$path" --method "$method" "$@" >/dev/null
}
adapter=/org/bluez/hci0
device="$adapter/dev_00_00_00_00_00_01"
setprop=org.freedesktop.DBus.Properties.Set
call / org.bluez.Mock.AddAdapter hci0 Synthetic
call "$adapter" "$setprop" org.bluez.Adapter1 Powered '<false>'
if timeout 20 "$1" >"$work/off" 2>&1; then exit 1; fi
grep -q 'Bluetooth powered off' "$work/off"
if grep -Eq 'StartDiscovery|Powered True' "$work/log"; then exit 1; fi
call "$adapter" "$setprop" org.bluez.Adapter1 Powered '<true>'

# The first report is cached. Only the second, live report carries a basic token.
call / org.bluez.Mock.AddDevice hci0 00:00:00:00:00:01 TEST
call "$device" "$setprop" org.bluez.Device1 ManufacturerData '<{uint16 1240: <[byte 0x01, 0x01]>}>'
timeout 30 "$1" >"$work/result" &
scan=$!
for i in $(seq 1 200); do
    if grep -q 'StartDiscovery' "$work/log"; then break; fi
    sleep 0.05
done
grep -q 'StartDiscovery' "$work/log"
call "$device" "$setprop" org.bluez.Device1 ManufacturerData '<{uint16 1240: <[byte 0x02, 0x01, 0x02, 0x03, 0x04]>}>'
wait "$scan"
grep -Fx 'Fujifilm advertisement BasicPairing' "$work/result"
test "$(grep -c 'StartDiscovery' "$work/log")" = 1
test "$(grep -c 'StopDiscovery' "$work/log")" = 1
if grep -Eq ' (Connect|Pair|WriteValue)( |$)' "$work/log"; then exit 1; fi
SESSION
