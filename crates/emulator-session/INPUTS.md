# Physical input across emulator hosts

## Goal

A control advertised by a running camera should work through the same physical
mechanism in an MCP session, a desktop window or an automated test. A client
must be able to hold the shutter halfway, inspect the camera, advance to full
press or release, and distinguish a delivered contact from a camera response.
Adding another firmware with a working panel should require no host changes.

## Where the paths diverge

[Host architecture](HOSTS.md) places the switch panel and contact driver on
the session. The desktop already sends individual edges to that driver.
MCP originally routed presses and turns through BoardRemote to get readiness
and scanner checks. That requires a complete remote description, including
menu tables, glyphs and scanout, before it can even attempt a button.
The control list came from the panel, so it could advertise an action the
remote refused. A plain press also could not name a shutter stage. Setting
a position rejects momentary controls.

Walkthroughs can apply both contact edges directly, wait for a scanner
record and then check the expected menu state. The camera host can do this
through the session without a CPU store watch. An execution failure in
the CPU backend remains a separate error.

The control compiler also needs live calibration for analog buttons. If
the explicit configuration location is absent, resolve the live pointer
from the firmware's referenced storage layouts when they agree. This still
requires actual calibration bytes to be loaded. Avoid inferring bands from
another body or reading a factory defaults image as the live state.

Three different events matter. The host can drive a contact, the firmware can
debounce it, and the application can act on it. A busy application can ignore
a correctly scanned press. A panel with only a timed hold cannot establish
that the scanner saw it. A photograph requires a separate observation of
capture. Neither a delay nor a completed queue proves a photograph was taken.

## Decisions

1. **Use the installed session panel as the authority.** Keep board wiring,
   calibration and available observations in the selected board graph. Replace
   a provisional boot panel once its calibration becomes available. Preserve
   a board's own final panel across the transition to REC and restore. No host
   switches on a body, firmware id or processor.
2. **Separate input delivery from navigation.** Build typed operations on
   the existing session primitives. Resolve the advertised id, pose and
   interface before changing contacts. Support a dial's push member and
   separate directional contacts as well as a true rotary encoder. Do not
   queue a hundred pulses into a bounded queue. Complete each pair in order.
   Keep menu navigation, text resolution and application-specific assertions
   in higher layers. A missing menu layout cannot block physical input.
3. **Run on guest time.** Use a bounded deadline, the board's clock and
   ordinary session windows. Check progress and propagate stopped execution.
   Observe a ready predicate where the camera supplies one, independently of
   remote menu facts. Never gate release on UI readiness. Keep the scanner's
   checks for each edge. Where the driver declares a minimum hold instead,
   respect it and report timed delivery. Apply optional settling after the
   requested operation. No store hook is required for a physical edge.
4. **Report the strongest evidence available.** Distinguish scanner checks,
   timed holds, direct device delivery and an unchanged position. Report
   the failed phase, id and cause on error. Keep the board's error if the CPU
   stops. Never replay uncertain inputs on a second backend. Keep current
   pose and queued transitions in session state so checkpoints stay coherent.
5. **Keep automation composable.** A short press includes release. A hold
   leaves the contact down across tool calls. A new shutter stage can advance
   an existing hold. A release frees the contact. Validate a whole request
   before mutation. A failed pulse should attempt cleanup if delivery started
   and surface any uncertain release. A held stage must be observable before
   another command runs.
6. **Keep boot, observation and input separate.** Report whether the camera
   reached REC, is still starting, or lacks a REC observation. Do not pass an
   unexecuted board off as ready. A missing screenshot or status layout
   should not make a successful input disappear.
7. **Treat supply controls independently of scanning.** Opening the switch
   changes the physical input immediately. Firmware can still run while it
   holds the supply. Report `powered_off` when the board loses power, drop
   the last frame and refuse button delivery while off. Closing the switch
   must bypass pending contacts. Rebuild the board with retained storage and
   physical positions, discarding any missed pulses. Rebind older named
   checkpoints through the portable format after board replacement.

## MCP contract

Use the exact ids, stages and positions returned by `camera_controls`.
`camera_press` accepts an optional `stage` and an `action` of `press` (the
default pulse), `hold` or `release`. A shutter requires an explicit stage on
press or hold. Release has no stage. `settle_ms` advances guest time after
the operation. `camera_turn` takes signed detents
using the advertised `turn_control` id. `camera_set` selects a
persistent position. `camera_touch` sends a press, drag or release at logical
screen coordinates. Tool replies keep the ordinary state and optional screen
and include the evidence for the action. A client checks application outcomes
separately.

For example, open a menu with `camera_press(control="menu_ok_button")`, then
call `camera_press(control="shutter_button", action="hold", stage="half")`.
Observe the menu and shutter state while held. Finish with
`camera_press(control="shutter_button", action="release")`. Supply the same
camera name to each call. A focus test would instead wait for a fresh focus
result before releasing.

## Implementation and qualification checklist

### Session operations

- [x] Resolve momentary ids, push members, named stages and positions from the
      installed driver. Reject invalid combinations before changing the panel.
- [x] Classify checked, timed and unobserved delivery using actual pose data.
- [x] Route encoder turns and two-contact dial steps through existing devices.
- [ ] Force an interrupted hold and a failed release and assert the error
      preserves the original execution failure and uncertainty.
- [x] Verify half to full, release, invalid stage, repeated input, queue bounds
      and checkpoint restoration with a held key.
- [x] Cover touch bounds, gesture ordering and release on the modeled surface.

### Boot and observation

- [x] Preserve a board-installed panel at REC. Rebuild only provisional wiring.
- [x] Test shutdown, stalled CPU counts, restart with queued input and
      restoring a pre-shutdown checkpoint on both X-E bodies.
- [ ] Compare cold and cached starts for panel parity across runtimes.
- [x] Use available UI readiness without requiring menu, text or screen data.
- [ ] Check status, screen capture and run-until-REC on each startup path.
- [ ] Keep genuine boot, wiring, calibration and CPU failures separately visible.

### MCP and other hosts

- [x] Publish the tool schema, descriptions, defaults and input evidence.
- [x] Remove the mandatory remote dependency from physical press and turn.
- [x] Support staged holds and releases, signed turns, positions and touch.
- [ ] Exercise the pulse cleanup path under a scanner timeout.
- [x] Bound contact waits and allow release while the UI is busy.
- [ ] Compare desktop, CLI and Python semantics against the same session tests.
- [x] Retain stronger remote navigation and task-specific observation checks.

### Regression matrix

- [x] Repeat a complete menu cycle from a restored idle checkpoint.
- [x] Open X70 and X-M1 to REC. Check that MENU/OK opens the menu, half
      closes it, a restored checkpoint keeps half held, full advances the
      hold and release returns to idle.
- [ ] Run a timed XP5 button through a fully booted session and test
      persistent dial delivery without a scanner.
- [x] Verify declared guest hold times and evidence classification in the
      driver. Check an X-T5 panel across boot holds and checkpoint restore.
- [x] Check a contact dial, rotary encoder, directional pad and touchscreen.
- [ ] Inject a backend stop during delivery. Check the phase and underlying
      error and verify that the host never replays the input on another CPU.
- [x] Exercise exact execution on Dynarmic and interactive execution on Unicorn.
- [ ] For every available runtime, compare
      advertised controls with supported actions. Count unavailable inputs,
      missing assets, unobserved REC and failed boots separately from passes.
- [x] Run end-to-end tool calls against the built server. Verify a newly
      started client sees the new schema and that failed calls leave the
      session inspectable.

## Verified scope

The catalog plan test covers 47 firmware selections. Twelve declare REC
observations, 20 start before their first instruction and 15 report planning
gaps. These counts measure planning coverage. They do not establish working
controls on 47 cameras.

| Check                    | Evidence                                                                                                                                                                                                                                                 |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| X70 1.10 and X-M1 1.50   | Stock MCP stdio sessions reached REC on both tested backends. MENU/OK opened the menu. Half closed it. Scanner checks passed for half, full and release, including after restoring a held checkpoint.                                                    |
| X-E2 4.11 and X-E2S 1.11 | Stock MCP sessions on Unicorn and Dynarmic switched OFF, stopped both CPUs, woke to REC and restored a named checkpoint. MENU/OK and half-press worked after wake and after restore. The scanner acknowledged Fn1 and both positions of the flash lever. |
| X-M1 calibration         | The storage layout supplied the live pointer. Supported controls rose from 4 to 13 in the same stock startup configuration.                                                                                                                              |
| X70 inputs               | A persistent aperture change and both directions of the command control produced scanner evidence. The encoder and touchscreen reported device delivery. Out-of-bounds touch and drag before press were refused.                                         |
| X-E2S 1.11 and X-T5 4.31 | Loader and board panel tests used the firmware library. The X-T5 check exercised power-on holds, checkpoint restore and a one-instruction budget. Full XP5 REC and cache parity remain open.                                                             |

The rollout is complete when every host can drive every action on its
installed panel, reports its evidence accurately, and no new body needs a
host-side mapping. Remaining hardware discovery belongs to the board and
catalog. An absent physical route must remain visible in coverage.
