# Platform library publication

`camera::publication` connects durable downloads to a platform photo library on
Unix and Windows. Use one private `storage::Disk` per platform library. Rust
owns transfer identity, local receipts and publication attempts. Native code
performs OS operations such as permission requests and importing the file.

`Library::new(&mut disk, publisher)` implements `wireless::import::Destination`.
Its `Publisher` receives a `Request` through
`async fn publish(&mut self, request: Request) -> wireless::Result<Decision>`.
The request contains `file`, a `storage::Publication` with the local file path,
and `pending`, a `Pending` containing the camera, original photo identity and
attempt number. Keep the file in place throughout publication. Do not move or
delete it while an attempt is in progress.

`Bridge::new(callback)` implements `Publisher`. The callback receives an owned
`Request` and a one-shot `Responder`. Enqueue these for the platform worker and
return promptly. After the OS operation finishes, call
`responder.respond(Decision::Saved)` for confirmed success or
`responder.respond(Decision::NotSaved)` for a definite negative result. Dropping
the responder cancels the wait and leaves the attempt pending.

A confirmed success records a platform-library receipt. Deleting the local
file afterward retains that receipt. The disk's `on_published` callback reports
local durable publication. Platform success is acknowledged separately through
the publisher's `Decision::Saved`.

`NotSaved` returns an error from completion and permits a later retry. The
original remains local. On retry, `resume` returns `photo.size`, then `complete`
retries publication without reading original bytes from the camera.
`publish_local(camera, photo).await` publishes an already saved local file. It
rejects photos with confirmed publication or an unresolved attempt.

A dropped publication future or a publisher error leaves an unresolved attempt.
After reopening the same disk, call `Library::pending()` to list those attempts.
Determine their actual platform outcome, then call
`resolve(&pending, Decision::Saved)` or
`resolve(&pending, Decision::NotSaved)`. Resolution checks the attempt number
and refuses stale attempts. An uncertain OS outcome remains pending until it
can be resolved. This prevents an automatic retry from duplicating an import
that may already have succeeded.

These interfaces define the shared adapter contract. Each platform integration
must implement and test its permission, acknowledgment and recovery behavior.
