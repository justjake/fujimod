# Offline recipe compatibility review

`settings::review(&caps, &snapshot, &recipe)` returns a `Review` without transport,
mutation or approval. Use it when previewing a portable recipe against a target
body's trusted capability map and recovery snapshot.

- `can_plan` is exactly the result of the original full `settings::plan` succeeding.
  It does not mean the operation is authorized or the camera still has this state.
- `is_compatible()` additionally requires no blocking issues, including matching
  snapshot identity, a documented writable body/firmware, a qualification reference,
  nonempty serial identity and an available target. It remains an offline result.
- `issues` contains typed field-level problems: unsupported settings and values
  (with allowed choices), missing recovery data, opaque original values, encoding
  width problems, target availability, write-order problems and unsatisfied
  requirements. Each requirement identifies the affected field, dependency,
  resulting value (or unknown) and allowed values. The original planner's error
  is also retained as `PlanRejected` so new planner checks cannot silently pass.
- `planned_changes` contains the complete ordered writes only when the full plan
  succeeds. Each entry includes before/after semantic values, exact bytes, whether
  the field was implicitly added and whether an equal value is being reapplied.
  No partial successful subset is offered when the full recipe fails.
- `omissions` lists snapshot fields not supplied by the recipe. Their values stay
  unchanged unless film-switch preservation reapplies them; unknown remembered
  values are represented by `None` rather than a fabricated default.
- `consequences` lists dependency-value transitions for all mapped fields, including
  omitted fields. Satisfaction is `None` for an unknown dependency, not false.
  This exposes controls becoming active/inactive even when no byte write is planned.

All review types implement `Debug` for previews. Diagnostics contain no identity
or serial fields, and do not copy the qualification string into output. Recipe
values and planner reasons are included. Display a separate user-selected camera
label if an application needs one.

The diagnostic scan evaluates requirements against snapshot values overlaid with
the complete requested recipe, and includes film-switch preservation. It never
substitutes a nearby film, drops an unsupported requested field or guesses a
missing prerequisite. It does not make a source camera's recipe compatible by
reusing that camera's wire encodings: target `Capabilities` supply the encodings.
Dynamic gating and recovery follow the existing [settings planner](src/settings.rs)
and [settings protocol evidence](SETTINGS.md).

After review, persist recovery data and obtain explicit application-level approval
before creating a `WritePermit`. `apply` still performs its own strict plan,
authorization, identity/mode and stale-state checks. A favorable review does not
replace any of those checks.

## Apply one reviewed patch

1. Capture the destination with `archive::capture` or load its recovery archive
   using `Archive::from_json` and the destination's trusted capability map.
2. Call `archive.prepare_recipe(&caps, slot, &requested)`. The resulting
   `SlotPatch` retains the archived destination and borrows the exact recipe
   and capabilities. Present `destination()`, `requested()` and `review()`.
   The requested recipe name labels the source. The patch leaves the
   destination slot name alone.
3. If the review succeeds, persist the recovery archive to durable storage
   before obtaining the user's approval. A caller must already have qualified
   this body and firmware. A string supplied to the SDK cannot establish the
   underlying evidence.
4. Call `patch.apply(&mut session, permit)`. This consumes the patch and
   permit. The writer checks the current camera identity, USB mode and
   destination property values again. The slot number identifies the target,
   independently of the displayed name. Inspect `ApplyFailure` for the
   mutation and rollback outcomes before preparing another review.
