# Registered PC AUTO SAVE receiver

`receiver::Receiver` is a synchronous worker API that combines the existing
listener, native async TCP connection and `import::receive`. Run it off the UI
thread. Bind once with `Receiver::bind(Purpose, Client, Limits)`, then call
`receive(destination, approve, &AtomicBool, progress)` for one registration or
one import. `bind_at` selects an explicit local IPv4 interface and test ports;
DSCPORT is never interpreted as the PTP port. Drop Receiver to release its
listening sockets. The default TCP Nagle behavior is preserved.

Approval runs twice: before notification with an offer/address, and before the
callback answer with its parsed request/name/model. Denied offers receive no
notification; denied callbacks receive no acceptance. Registration returns
`Outcome::Registered` without connecting PTP. Approval is caller policy, not
cryptographic camera authentication. The callbacks must return promptly.

Imports return discovery information, the PTP camera name and final progress.
Saved receipts use that camera name plus the original `Photo` identity. The
caller supplies `import::Destination`: its saved-list checks, validated resume,
publication and receipts are reused without duplicating storage logic. Use
`storage::Disk` for durable no-clobber publication and interrupted-prefix
validation; configure `with_geotagging` and `on_published` before passing it to
the receiver. Custom destinations must honor the same no-overwrite and durable
receipt contract. Progress includes current photo size/bytes and batch counts.

The overall deadline spans discovery and import. Discovery and PTP introduction
also have a handshake bound. Cancellation is checked while idle (up to 250 ms),
at 10 ms intervals during native connections/import, and between import
transactions. Returning false from progress requests cancellation while
work remains. The notification after publishing the last photo is informational. Existing
import code attempts its protocol abort for cooperative cancellation and
transfer failures. A cleanup grace period bounds stalled cancellation/abort;
a hard timeout drops the owned session/socket. A blocked caller callback or
synchronous Destination implementation cannot be preempted; caller methods
must return promptly or yield async Pending. Interrupted streams are not reused
or reconnected automatically. Partial destination state stays available for a
later validated resume. Files published before a later transfer or cleanup
error retain their receipts. Check the destination before retrying.

Loopback tests cover pre-approval, registration, cancellation during handshake,
deadlines, and a full synthetic photo transfer through Disk, including the
GPS readback and a second import with zero new photos after reopening the store. No hardware compatibility claims are added.

Cancellation from discovery, the atomic flag or progress is normalized to
`Error::Canceled`; expired operation/handshake deadlines produce `TimedOut`.
A reported abort failure is retained as `Error::Cleanup { cause, cleanup }`,
including the original normalized cancellation/timeout cause. Setup has no
cleanup grace: cancellation drops the pending connection/introduction rather
than allowing a new command session to open during that grace. Grace applies
only after session establishment. Ordinary transfer errors use the import
protocol's existing abort and remain bounded by the overall operation budget.
