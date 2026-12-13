# Contributing to Companion

Start with the [Developer Preview](README.md#developer-preview). From the
repository root, run `mise run companion-test`, then choose a shell with
`mise run companion-ios`, `mise run companion-mac` or
`mise run companion-android`. Use Design Studio for repeatable input.
Its images and camera replies are examples. No camera, credentials or
personal photos are required.

## Walkthrough — add a Library filter

Follow the existing **On Camera** filter. Open Evergreen, go back to
Library, select On Camera, then switch between X70 and X100T. Evergreen
appears on X100T. Both cameras also have custom films outside C1–C7.

1. **Start in Rust.** In [the library tests](core/src/recipes/tests.rs),
   follow `studio_collection_filters_and_remixes_keep_the_source_intact`.
   For example, to add a **Protected** filter, select it with
   `LibraryEvent::Filter { id: "Protected".into() }`. Assert that Cinematic
   Gold appears, Late Summer does not, and searching by author narrows
   the results. Run the test before implementing the filter.
2. **Project the available choices and rows together.** In
   [Library::browser](core/src/recipes.rs), add the filter to the existing
   choices and use `item.protected()` for the predicate. Keep the original
   file and its remix distinct. The selected camera's collection comes
   from [Companion::view](core/src/application.rs). Select by stable ID,
   even when names match.
3. **Check both renderers.** [SwiftUI](apple/Sources/Recipes.swift)
   and [Compose](android/app/src/main/kotlin/com/fujimod/studio/Settings.kt)
   already iterate over the filters and send the typed selection back to
   Crux. This example needs no shell-specific predicate or new event.
   For a new control type, change the Rust view and event first. Run
   the launch tasks to regenerate the bindings, then implement the native
   presentation on both platforms. Generated sources stay in build folders.
4. **Exercise it.** Run `mise run companion-test` from the root, then
   [the native checks](BRIDGE.md#verification). Follow the existing
   [Apple UI test](apple/UITests/CompanionUITests.swift) and
   [Compose test](android/app/src/androidTest/kotlin/com/fujimod/studio/StudioTest.kt)
   for navigation, selection and recovery. Include matched before and after
   captures and the devices tested in the pull request.

## When the camera must respond

Follow [Set as Current](BRIDGE.md#set-as-current). The button sends the
event supplied by Crux. Rust validates the intended camera and revision,
emits a typed request, and projects the pending state. The adapter resolves
that request ID exactly once. Try switching cameras before the response,
then choose Timeout and confirm that Refresh Camera reads back the setting.
A redraw must never initiate a write.

## Places to contribute

| Area            | First change                                          | Evidence to include                                                    |
| --------------- | ----------------------------------------------------- | ---------------------------------------------------------------------- |
| Custom settings | Add the Protected filter above                        | Search and filter tests on the original and remix                      |
| Camera          | Model reconnecting after a dropped network            | Switch cameras while a transfer is running                             |
| Review          | Apply a star rating to a multi-photo selection        | Select across dates and preserve the selection through a filter change |
| Record          | Render drive controls alongside a simulated live view | Reach still and video controls directly on a small screen              |
| Android         | Add a MediaStore publication adapter                  | Verify an interrupted save and a repeated offer                        |
| Apple           | Test photo delivery during background transitions     | Report device, OS, lock state and saved asset count                    |

Keep protocol work in the shared Rust services. Keep system permissions,
photo publication and sharing in the native adapters. Use a separate
hardware test for any claim about camera behavior.
