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
The control list comes from the panel, so it can advertise an action this
route refuses. A plain press also cannot name a shutter stage. Setting a
position rejects momentary controls.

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

## MCP contract

Use the exact ids, stages and positions returned by `camera_controls`.
`camera_press` accepts an optional `stage` and an `action` of `press` (the
default pulse), `hold` or `release`. A shutter requires an explicit stage on
press or hold. Release has no stage. `settle_ms` advances guest time after
the operation. `camera_turn` takes signed detents. `camera_set` selects a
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

- [ ] Resolve momentary ids, push members, named stages and positions from the
      installed driver. Reject invalid combinations before changing the panel.
- [ ] Classify checked, timed and unobserved delivery using actual pose data.
- [ ] Route encoder turns and two-contact dial steps through existing devices.
- [ ] Verify held half, half to full, release, invalid stage, repeated input,
      queue bounds, interrupted delivery and restoration with a held key.
- [ ] Cover touch bounds, gesture ordering and release on the modeled surface.

### Boot and observation

- [ ] Preserve a board-installed panel at REC. Rebuild only provisional wiring.
- [ ] Test cold and cached starts, snapshots and power cycles for panel parity.
- [ ] Use available UI readiness without requiring menu, text or screen data.
- [ ] Check status, screen capture and run-until-REC on each startup path.
- [ ] Keep genuine boot, wiring, calibration and CPU failures separately visible.

### MCP and other hosts

- [ ] Publish the tool schema, descriptions, defaults and input evidence.
- [ ] Remove the mandatory remote dependency from physical press and turn.
- [ ] Support staged holds and releases, signed turns, positions and touch.
- [ ] Bound progress and cleanup, including when the UI becomes busy after press.
- [ ] Compare desktop, CLI and Python semantics against the same session tests.
- [ ] Retain stronger remote navigation and task-specific observation checks.

### Regression matrix

- [ ] With a firmware library, open X70 and X-M1 to REC. Verify MENU/OK
      opens the menu, half-press closes it while full stays released, and
      release returns both contacts to idle. Repeat after checkpoint restore.
- [ ] Verify a panel without scanner records uses declared timing and never
      reports scanner confirmation. Include an XP5 panel and a persistent dial.
- [ ] Check a contact dial, rotary encoder, directional pad and touchscreen.
- [ ] Exercise exact and interactive execution, including Unicorn and Dynarmic
      where available. Distinguish a missing watch feature from a guest CPU
      error. Record the failing operation and backend without automatic retries.
- [ ] Enumerate bundled firmware plans. For every available runtime, compare
      advertised controls with supported actions. Count unavailable inputs,
      missing assets, unobserved REC and failed boots separately from passes.
- [ ] Run end-to-end tool calls against the built server. Verify a newly
      started client sees the new schema and that failed calls leave the
      session inspectable.

The rollout is complete when every host can drive every action on its
installed panel, reports its evidence accurately, and no new body needs a
host-side mapping. Remaining hardware discovery belongs to the board and
catalog. An absent physical route must remain visible in coverage.
