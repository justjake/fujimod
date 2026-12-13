# Auto Import while shooting

Pair a FujiMod X70 1.10 once by QR. The camera joins the iPhone's Personal
Hotspot. Leave the phone locked in a pocket, keep shooting in REC and find
the original JPEGs in Photos. An outage can delay delivery. The camera must
catch up from the SD card without a visit to playback or a manual import.

**First decision.** Can a new shot reach Photos after 15 minutes of silence
with the iPhone locked and the camera disconnected from Wi-Fi? Test that
before choosing how long to power the radio. Record any startup action
required each time the user goes shooting.

See the [product scope](SPEC.md#connection-and-shooting), [current receiver](README.md#receiver-and-platform-adapters)
and [QR setup](README.md#pair-an-x70-with-an-iphone). The existing path
accepts one paired sender, one JPEG per authenticated connection on TCP
55743, and checks for a receipt before requesting bytes. Keep Nagle enabled.
Stock PC AUTO SAVE remains a separate playback operation. Never switch to it
silently. A Studio animation, a simulator run and a physical delivery answer
different questions. Only the last qualifies a device.

## How to take one task

Give one contributor one unchecked ID, the base revision, the relevant
paths or device setup, and the evidence from its prerequisites. IDs indicate
the suggested order.
Follow the explicit dependencies first. For an item spanning several
boundaries, assign one boundary or failure case per pass. For a device
matrix, assign one configuration per pass. Review each pass before starting
the next and close the item only when all its cases pass. Keep changes to
the named behavior and its tests. If a prerequisite fails, report the first failing
step and a reproducer. Leave any protocol, permission or product decision
to the reviewer before implementing dependent items.

For each handoff, report the ID, revision, changed paths, exact command or
trial, expected and observed results, and remaining failures. The reviewer
reads the diff, reruns the smallest reproducer and checks the negative case
before checking the box. Record device results by model and OS build. Keep
credentials, QR images, personal photos, locations and device identifiers
out of reports. Use synthetic data in automated tests.

- For a Rust change, add the focused regression first. From
  `apps/companion/core`, run `mise exec -- cargo test --locked --lib TEST_NAME`.
  From the repository root, run `mise run companion-test` at handoff.
- For shared event or view changes, regenerate both bindings and run the
  [bridge checks](BRIDGE.md#verification). Use `mise run companion-test-apple`
  and `mise run companion-test-android` for the affected shells. Keep policy
  in Crux and native API calls in adapters. Never hand-edit generated types.
- Camera tasks describe the observable sender behavior. Test with controlled
  inputs first. Schedule physical trials separately with the device owner.
  Record an unavailable device as untested.

### First assignments

| Start | Scope for one pass | Stop for review when |
| --- | --- | --- |
| T01 | Run the two named Rust tests on the proposed app revision. No edits. | Report the two test names, counts and any failures. A filter matching zero tests fails. |
| T02 | Add only a synthetic invitation decoder test and decoder to the live example. Follow [payload](core/src/pairing.rs). | Run `mise exec -- cargo test --locked --example live` from `core`. Return the diff before wiring stdin. |
| T04 | Trace one synthetic exchange on the receiver, using a fake publication callback. | Show the ordered events on success and disconnect. Add device timings in a separate pass. |
| T05 | Run just QR cancel and approval on the physical pair. | Report both outcomes and any required hotspot interaction before T06. |

T01 and T05 can start together. Revoke any test pairing before switching
peers on the same phone. T04 can start without T02 or T03. For changes to
a shared interface, review the typed Rust events first, then assign one
native adapter at a time. Keep each intermediate build working.

## 0. Prove the physical path

Start with the current JPEG protocol. Keep the test sender and X70 trials
independent so that a tooling problem cannot block the first camera trial.

### Receiver baseline

- [ ] **T01 · Reproduce receipt handling.** Run
  `authenticated_retries_and_duplicate_receipt` in [live.rs](core/src/receiver/live.rs)
  and `recovery_requires_an_exact_asset_or_an_explicit_current_retry` in
  [stage.rs](core/src/stage.rs). Then follow the [simulator trial](README.md#transfer-while-shooting-on-the-simulator)
  on iOS 27. Send one file twice. Require one original and zero image bytes
  on the repeat. Record the app revision and simulator build.
- [ ] **T02 · Prepare a physical test peer.** Extend [the live example](core/examples/live.rs)
  to consume a disposable [FM1 invitation](README.md#pairing-wire-format)
  from a private input stream. Decode in memory, reject malformed lengths,
  and use only its key for the exchange. Test valid, truncated and wrong-key
  inputs. Neither the code nor credentials may reach logs, arguments or
  history. Keep the existing 36-byte simulator input working. Leave
  [the simulator key export](apple/Sources/Pairing.swift) simulator-only.
- [ ] **T03 · Isolate the phone.** On a test phone with disposable hotspot
  credentials, grant Local Network and Photos add access in the foreground.
  Join the hotspot from the host and use its DHCP gateway as the phone
  address. Decode a fresh QR locally into T02's input without saving an
  image. Confirm Save Pairing on the phone. Send one known JPEG with a
  fresh timestamp, then repeat it. Compare the unmodified Photos export
  with the source by SHA-256 and count assets. Revoke the test pairing
  before pairing the camera.
- [ ] **T04 · Trace one delivery.** Add opt-in, redacted timing events at
  receiver accept, authentication, first and last byte, [PhotoKit completion](apple/Sources/Library.swift),
  durable receipt and reply. Use a run-local sequence number. Verify an
  interrupted stream has no success event and a duplicate has no body.
  Keep the trace readable after unlock without a debugger.

### X70 and iPhone

- [ ] **T05 · Pair from scratch.** Can start independently. Record the app,
  camera build and iOS 27 version. Follow [physical QR setup](README.md#pair-an-x70-with-an-iphone)
  with 2.4 GHz compatibility enabled where available. Cancel the first scan,
  confirm no trust change, then approve a fresh code. Distinguish saved
  credentials from the first authenticated exchange. Record whether
  returning to Personal Hotspot settings was necessary for association.
- [ ] **T06 · Shoot through a transfer.** Stay in REC. Take a full-size JPEG
  and press the shutter again while the first is transferring. Check both
  SD card originals against unmodified Photos exports, capture times and
  asset counts. Confirm the second exposure actually began before the first
  receipt. Repeat with a shot during Wi-Fi association.
- [ ] **T07 · Try the pocket sequence.** After T04 and T06, unplug the
  phone, detach the debugger, enable approximate geotagging, get a fix and
  lock. Let the queue empty and confirm disassociation. After 15 minutes,
  shoot without touching the phone. Record association, DHCP, authentication,
  PhotoKit completion and receipt relative to unlock. Repeat with geotagging
  off and after a camera power cycle. Count delivery after unlock as a miss.
- [ ] **T08 · Locate the first failure.** After T03 and T07, repeat the
  failing delay (or 15 minutes if all passed) with the host already
  associated, then with the host rejoining. If association fails, isolate
  hotspot availability. If connected but unauthenticated,
  check reachability and listener lifecycle. If authenticated, inspect staging,
  Photos and the receipt in order. Reproduce the smallest failing case twice.
  Keep successful host results separate from camera evidence.
- [ ] **T09 · Review the result.** Publish a sanitized row for each tested
  combination using the table below. Choose the first failing component for
  repair and rerun T07 after that repair. If delivery requires foregrounding,
  describe the result as deferred delivery. Keep locked delivery open.

| Device builds | Peer and radio state | Lock delay | Location | First failing step | Saved before unlock / offered | Unique originals | Recovered later |
| --- | --- | --- | --- | --- | --- | --- | --- |
| _Record per run_ | | | | | | | |

**Decision after T09.** Separate a cold hotspot failure from an unavailable
listener. In the first case prioritize the radio comparison in B02. In the
second prioritize P02–P04. If a transfer stalls after authentication start
with P05–P07. Do not change the wire format to diagnose a radio failure.

## 1. Make camera delivery survive interruptions

Start after T06. Keep the JPEG on the SD card until the user chooses to
delete it. A receipt retires work and never deletes a photograph.

### Capture and recovery

- [ ] **C01 · Establish the capture boundary.** Inject a filename event
  before the file exists, a growing file and a completed save. The capture
  callback only copies bounded metadata. Defer reads and networking, yield
  to camera writes and offer only the completed original. Verify a failed
  save cannot produce an empty or partial Photos asset.
- [ ] **C02 · Define capture identity.** Write failing examples for counter
  wrap, two folders, an SD card swap, a clock reset and two distinct photos
  with the same filename, timestamp and size. Compare with [the current
  receipt key](core/src/stage.rs). Review a stable per-capture ID and its
  lifetime across retries, restarts and re-pairing before changing either peer.
- [ ] **C03 · Persist pending work.** Implement the reviewed identity and
  a small SD card checkpoint or journal in the deferred worker. Scope it to
  the destination and SD card. Interrupt before and after each durable update.
  Reboot must recover every unacknowledged original still present. A torn
  update must preserve the previous valid checkpoint.
- [ ] **C04 · Reconcile missing events.** Record a starting boundary when
  Auto Import is enabled. Reconcile after boot, overflow and SD card reinsertion.
  Exercise more than 64 offline shots, a crash before enqueue and a folder
  rollover. Recover all eligible files without importing the older library.
  Measure peak RAM and bound scan work between exposures.
- [ ] **C05 · Isolate bad files.** Put a delayed save, deleted file, missing
  capture time, unsupported filename and oversized file ahead of a valid
  JPEG. Retry transient failures, surface permanent skips with a reason,
  and deliver the valid file. Verify an SD card swap never reads a stale path.
- [ ] **C06 · Retry transport failures.** Drop the link during association,
  authentication, body transfer and final receipt, one case per run. Back
  off with a cap and yield to new captures. Restore the link and require
  eventual delivery. A lost receipt must cost zero additional JPEG bytes.
- [ ] **C07 · Test destination changes.** Queue two files offline, attempt
  a failed pairing replacement, then replace successfully. Preserve the old
  recoverable state on failure. After success, no old work can reach the new
  phone. Verify disabling delivery stops retries and forgetting revokes trust.

### Pairing and protocol changes

- [ ] **C08 · Review a versioned exchange.** After C02 and T09, specify a
  mutual proof before the first JPEG, stable camera and capture IDs, model,
  versions, capabilities, clock sample and pending count. Define field sizes,
  authenticated boundaries and unsupported-version behavior. Review synthetic
  byte vectors with both peers before implementing. Keep the existing JPEG
  path as the control during the experiment.
- [ ] **C09 · Implement the receiver half.** In [live.rs](core/src/receiver/live.rs)
  and the host peer, exercise the reviewed vectors. Wrong key, replay,
  truncation and unsupported version must not create trust, a file or a
  receipt. A successful empty exchange must identify the camera without
  creating a Photos asset.
- [ ] **C10 · Implement the camera half.** Join on explicit QR approval,
  authenticate against C09 and report the reviewed fields. Test cancel,
  timeout and a changed password. Confirm the connection before exposure,
  then transfer a JPEG without entering playback. Reject a superseded code.
- [ ] **C11 · Bind receipts to captures.** Update [staging](core/src/stage.rs)
  and [transfer records](core/src/transfer.rs) for C02's collision cases.
  Verify same-capture retries deduplicate, distinct captures survive and
  legacy saved receipts stay readable. Repeat C06 against both real peers.
- [ ] **C12 · Expose camera controls.** After C07, add enable and pause
  first. Show pending count and last failure from the worker, then add
  confirmed Forget. Test each action using native camera input. A pause
  survives reboot, resume drains pending work and canceling Forget preserves
  trust. Agree on whether shots taken while paused are eligible before coding.

**Camera acceptance.** Shoot 100 numbered JPEGs including a run of more
than 64 while offline. Interrupt one transfer, power-cycle with work pending,
reconnect, and compare the complete sets of original hashes and asset counts.
Require 100 matching originals, zero duplicates and no missing items. Verify
that a manually deleted Photos asset stays deleted on another offer.

## 2. Connect the production iPhone receiver

After T01, P01–P08 can proceed on the current protocol. Use the physical
results from T07–T09 to prioritize fixes. A listener can disappear on
[suspension](https://developer.apple.com/forums/thread/840808). Request
[background location](https://developer.apple.com/documentation/corelocation/handling-location-updates-in-the-background)
only for user-enabled geotagging. Test delivery independently of that choice.

### Session lifetime and publication

- [ ] **P01 · Separate preference from runtime.** In [Connection::update](core/src/connection.rs)
  model Auto Import for the paired camera independently of worker state.
  Replay Launch, Start, permission response, Stop and relaunch. Expect one
  running receiver when enabled and none after explicit Stop. A stale grant
  after Stop must do nothing. Preserve stock registration behavior.
- [ ] **P02 · Recover from expiration.** Feed active transfer, Expired,
  Ended and foreground events to Crux. Restart an enabled receiver once
  after the old worker exits. Reverse the last two events, duplicate them
  and inject an old expiration. Expect no concurrent worker or lost restart.
  Repeat with Stop and Forget and expect no restart.
- [ ] **P03 · Restore the listener.** Forward native lifecycle and network
  changes through [Session.swift](apple/Sources/Session.swift). Recreate a
  defunct listener in [receiver.rs](core/src/receiver.rs) under P02's policy.
  Disconnect and restore Wi-Fi while idle, then send a fresh offer without
  relaunching. Verify no port conflict or fallback to stock discovery.
- [ ] **P04 · Finish active work.** In [TransferRuntime.swift](apple/Sources/TransferRuntime.swift)
  count task starts and ends across success, failure, cancellation and
  expiration. Require one release per grant, no idle task and no acknowledgment
  of unfinished work. Repeat T07, distinguishing a shot begun before lock
  from one begun after lock.
- [ ] **P05 · Check locked storage.** On a phone unlocked once since boot,
  exercise [Keychain access](apple/Sources/Pairing.swift), creation and rename
  of the partial file, receipt preparation, Photos save and receipt commit
  while locked. Identify the first denied operation. Simulate unavailable
  protected data and retry after unlock without losing the key or offer.
- [ ] **P06 · Exercise publication boundaries.** Extend [stage tests](core/src/stage.rs)
  at partial write, prepared asset ID, Photos completion and receipt commit.
  Repeat the [interrupted simulator save](README.md#transfer-while-shooting-on-the-simulator).
  Restore only the exact committed asset. With add-only access leave an
  ambiguous save pending for explicit resolution, allow other files through,
  and prove a stale retry token cannot authorize another import.
- [ ] **P07 · Recover from resource errors.** Inject permission denial,
  storage exhaustion and PhotoKit transaction failure individually at
  [Library.save](apple/Sources/Library.swift) or its test adapter. Expect no
  success receipt or orphan thumbnail. Restore the resource and retry the
  same original. Require one asset and no repeated permission prompts.
- [ ] **P08 · Match delayed locations.** Extend [Transfers::closest](core/src/transfer.rs)
  tests with fixes before and after capture, exactly 300 seconds away,
  beyond 300 seconds and no fix. Import 15 minutes later. Check capture
  location and time on the asset, no stale location and unchanged JPEG bytes.
- [ ] **P09 · Recover the location track.** After reviewing retention limits,
  persist only a bounded, protected history while enabled. Relaunch between
  capture and delivery. Test expiry, opt-out and revoked permission. Clear
  retained fixes on opt-out and never block an untagged save.
- [ ] **P10 · Correct clock skew.** After C10, compare the camera clock
  sample with phone time. Test a known offset, a zone change and an
  ambiguous local timestamp. Apply a trustworthy correction only for the
  matching camera and interval. An uncertain match must leave location unset.

### Pairing, Camera and Review

- [ ] **P11 · Close the QR loop.** After C09, model pending invitation,
  proof, confirmation, timeout and cancellation in Crux. Exercise proof
  before and after user confirmation. Commit trust only with both. Clear
  temporary material on cancel or expiry and ignore late responses. Verify
  with C10 on the X70. The first photograph should require no further setup.
- [ ] **P12 · Drive Camera from Crux.** After P01 and P11, project paired,
  listening, authenticated, receiving, waiting and actionable errors. Show
  the last confirmed transfer and any known pending count. Never infer an
  active camera from an open socket, or a zero backlog from missing data.
  Switch tabs during a real transfer and confirm progress continues.
- [ ] **P13 · Connect the native controls.** Render P12 in SwiftUI. Send
  typed events for Auto Import, Geotag Photos and Forget. Verify VoiceOver
  labels and that one tap causes one transition. Keep sample progress in
  Studio only. Repeat T05–T07 from the regular app launch.
- [ ] **P14 · Group Import History.** From [durable receipts](core/src/stage.rs)
  group by source camera, transfer method and shooting session. Review the
  session boundary rule first. Test 100 photos across two sessions, a retry
  and a manual import. Verify counts, time ranges and pagination after
  relaunch. Open history from Review without changing the selected camera.

**Phone acceptance.** Start a paired session, leave Camera, lock the phone
and shoot. Verify the supported cases save before unlock and unsupported
cases catch up automatically once execution resumes. Reopening Camera must
show the right last success, pending work or recovery action.

## 3. Choose a radio policy from measurements

Start B01 with T06. Use T09 to choose the first comparison in B02.
Use T04's timing events and the same camera settings, SD card, file sizes,
shot schedule, phone screen state and signal conditions. Record power-saving
settings and starting charge. Compare like runs on unplugged devices.
Use monotonic durations within each device. For shutter-to-Photos timing
measure clock offset and uncertainty or use one external time reference.

- [ ] **B01 · Establish a baseline.** Run a fixed single-shot and burst
  sequence with delivery disabled. Record shutter response, blocked shutter
  presses, burst length, time for the buffer to clear and sleep behavior.
  Repeat at least three times and report the range.
- [ ] **B02 · Compare radio policies.** Repeat B01 with immediate disconnect
  on drain, a timed idle hold and continuous association while awake. Log
  association attempts, DHCP time, first-byte latency, idle connected time
  and retries. Hold all other variables constant. Include a shot while
  connecting, one mid-send and one after sleep and wake.
- [ ] **B03 · Run the lock matrix.** For each candidate still viable after
  B02, run separate idle trials at 30 seconds, 5, 15, 30 and 60 minutes.
  Cross geotagging off/on, stationary/walking and associated/disconnected.
  Reset between trials so an earlier shot cannot keep the next trial warm.
  Repeat failures and report successes over attempts for each combination.
- [ ] **B04 · Measure power.** Compare idle, location only, receiver only
  and both together. Measure each device separately over equal idle periods
  and identical 100-shot runs. Report charge change per hour and per 100
  shots, duration, retries and measurement resolution. Extend a run if drain
  is too small to distinguish. Repeat the chosen setup in Low Power Mode.
- [ ] **B05 · Tune one variable at a time.** Start with the current 8 KiB
  chunks. Compare one alternate read size or yield interval per run, then
  location accuracy and sample frequency independently. Interrupt a send
  under weak signal. Reject any setting that loses a shot, blocks capture,
  corrupts a file or makes stale geotags more likely.
- [ ] **B06 · Decide the default.** Compare successful delivery before
  unlock, camera responsiveness, energy cost and latency side by side.
  Record the reviewed policy and idle interval. If reconnect still requires
  a user action, try an optional Personal Hotspot Shortcut and document the
  minimum repeatable startup sequence separately from unattended results.

**Proposed targets.** For full-size single JPEGs report sample count, median
and 95th percentile separately for warm and cold connections. Aim for p95
under 5 seconds warm and 15 seconds cold from shutter to Photos. Report
misses separately so timeouts cannot improve the percentile. Require byte
equality, no added shutter stalls against B01 and no per-photo interaction.
Record results before setting a battery budget.

## 4. Harden and extend

H01 starts immediately. After the single-camera acceptance runs, H02,
H05, H07, H08 and H10 can proceed independently with their own test devices.
Complete the trust review before distributing a build with real credentials.
Keep experimental features off until their own trials pass.

- [ ] **H01 · Review credential exposure.** Start alongside T01. Trace the
  QR, temporary invitation, phone Keychain item and camera storage. Document
  what a lost SD card or copied QR reveals. Decide how to protect or remove
  reusable credentials. Test expiry, replacement, both devices' Forget
  actions and revocation of an old key. Check that logs, backups and app
  switching previews do not disclose secrets.
- [ ] **H02 · Separate camera identities.** After C11 and P01, migrate one
  stored pairing into a registry. Pair two bodies of the same model, each
  offering the same filename. Verify independent preferences, keys and
  receipts. Forget one and confirm the other still receives.
- [ ] **H03 · Receive concurrently.** After H02, route three authenticated
  peers to independent pending work. Isolate staging before parallel writes
  to today's shared `incoming.part`, or serialize publication safely.
  Stall one peer, switch the selected camera and finish the other two.
  Verify every history row and receipt belongs to its sender.
- [ ] **H04 · Send location to the camera.** After P10, add an independently
  selectable capture-time location capability. Test fresh, expired and
  revoked fixes. Inspect SD card EXIF before import, suppress redundant
  updates and verify that switching cameras cannot send a fix to an
  unauthorized body. Preserve independent phone-side tagging.
- [ ] **H05 · Shoot RAW+JPEG.** With JPEG-only delivery enabled, verify one
  JPEG per exposure, no RAW bytes sent and both SD card originals intact.
  Test RAW-only captures and a return to JPEG without blocking the queue.
- [ ] **H06 · Qualify optional RAW.** Review format negotiation and size
  limits before extending the JPEG path. Use separate resource identities,
  interrupt a large transfer and verify the original RAW and JPEG after
  retry. Expose the option only for tested sender and library combinations.
- [ ] **H07 · Qualify X100T 1.11.** Repeat T05–T09, the 100-shot recovery
  sequence and B01–B04 on this body. Record differences in capture events,
  radio behavior and file naming. Share delivery policy across bodies.
- [ ] **H08 · Publish on Android.** Implement MediaStore staging and
  publication through the existing Rust worker and native adapter. Kill
  the process before and after publication. Reconcile the exact item,
  clean unfinished entries and verify one visible original on retry.
- [ ] **H09 · Test Android background delivery.** After H08, implement
  user-controlled receiving with Android lifecycle and permission events
  feeding Crux. Repeat T07 and B03 on a physical phone, including revoked
  permissions and process recreation. Record OEM, OS and power settings.
- [ ] **H10 · Qualify iPad and Mac separately.** For each platform record
  the actual network topology and reachable destination. Check whether
  the hotspot gateway is the receiver before trying FM1. Test app switching,
  sleep, wake and destination-library access. Mark unsupported combinations
  explicitly and repeat the interrupted publication test for supported ones.
- [ ] **H11 · Publish the verified matrix.** For each body, OS, network
  topology and location setting, report required startup actions, locked
  success rate, catch-up behavior, latency and battery results. Gate the
  corresponding Crux capabilities on this evidence. Reserve hands-free
  delivery for trials that finish before unlock without leaving REC.
