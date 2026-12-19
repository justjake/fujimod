"""Reissue signed shortcuts on macOS. Use --automation-only to keep the Settings links."""

import argparse
import plistlib
import subprocess
import tempfile
import uuid
from pathlib import Path

RESOURCES = Path(__file__).resolve().parent / "Resources"


def open_url(url: str) -> list[dict]:
    url_id = str(uuid.uuid4()).upper()
    return [
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.url",
            "WFWorkflowActionParameters": {
                "UUID": url_id,
                "WFURLActionURL": url,
            },
        },
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.openurl",
            "WFWorkflowActionParameters": {
                "UUID": str(uuid.uuid4()).upper(),
                "WFInput": {
                    "WFSerializationType": "WFTextTokenAttachment",
                    "Value": {
                        "OutputName": "URL",
                        "OutputUUID": url_id,
                        "Type": "ActionOutput",
                    },
                },
            },
        },
    ]


def workflow(name: str, pane: str, *, return_to_camera: bool = False) -> bytes:
    actions = open_url(f"settings-navigation://com.apple.Settings.{pane}")
    if return_to_camera:
        # The shortcut owns the pause while Settings is in front. Opening
        # Settings does not mean the camera has joined the hotspot.
        actions.append({
            "WFWorkflowActionIdentifier": "is.workflow.actions.delay",
            "WFWorkflowActionParameters": {"UUID": str(uuid.uuid4()).upper(), "WFDelayTime": 1},
        })
        actions.extend(open_url("fujimod://camera"))
    return plistlib.dumps(
        {
            "WFWorkflowName": name,
            "WFWorkflowClientVersion": "2600",
            "WFWorkflowMinimumClientVersion": 900,
            "WFWorkflowMinimumClientVersionString": "900",
            "WFWorkflowIcon": {
                "WFWorkflowIconGlyphNumber": 59511,
                "WFWorkflowIconStartColor": 463140863,
            },
            "WFWorkflowTypes": [],
            "WFWorkflowInputContentItemClasses": [],
            "WFWorkflowImportQuestions": [],
            "WFWorkflowActions": [
                *actions,
                # Discard the URL so Shortcuts doesn't offer it as a result.
                {
                    "WFWorkflowActionIdentifier": "is.workflow.actions.nothing",
                    "WFWorkflowActionParameters": {"UUID": str(uuid.uuid4()).upper()},
                },
            ],
        },
        fmt=plistlib.FMT_BINARY,
    )


def enable_hotspot(name: str, bundle: str) -> bytes:
    return plistlib.dumps(
        {
            "WFWorkflowName": name,
            "WFWorkflowClientVersion": "2700",
            "WFWorkflowTypes": [],
            "WFWorkflowInputContentItemClasses": [],
            "WFWorkflowImportQuestions": [],
            "WFWorkflowIcon": {
                "WFWorkflowIconGlyphNumber": 59511,
                "WFWorkflowIconStartColor": 463140863,
            },
            "WFWorkflowTriggers": [
                {
                    "WFTriggerIdentifier": "WFAppInFocusTrigger",
                    "WFTriggerUUID": str(uuid.uuid4()).upper(),
                    "WFTriggerSerializedParameters": {
                        "WFSelectedApps": {"BundleIdentifier": bundle, "Name": "Fujimod"},
                    },
                }
            ],
            "WFWorkflowActions": [
                {
                    "WFWorkflowActionIdentifier": "is.workflow.actions.personalhotspot.set",
                    "WFWorkflowActionParameters": {
                        "UUID": str(uuid.uuid4()).upper(),
                        "state": True,
                    },
                }
            ],
        },
        fmt=plistlib.FMT_BINARY,
    )


def sign(name: str, resource: str, data: bytes) -> None:
    with tempfile.TemporaryDirectory() as directory:
        source = Path(directory) / f"{name}.shortcut"
        source.write_bytes(data)
        signed = Path(directory) / f"{resource}.generated.shortcut"
        subprocess.run(
            ["shortcuts", "sign", "--mode", "anyone", "--input", source, "--output", signed],
            check=True,
        )
        (RESOURCES / signed.name).write_bytes(signed.read_bytes())


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--automation-only", action="store_true")
    modes.add_argument("--recovery-only", action="store_true")
    args = parser.parse_args()
    if not args.automation_only:
        name = "Fujimod Hotspot Recovery"
        sign(name, "HotspotRecovery", workflow(name, "PersonalHotspot", return_to_camera=True))
        if args.recovery_only:
            return
        for label, pane in [("Wi-Fi", "WiFi"), ("Personal Hotspot", "PersonalHotspot")]:
            name = f"FugakuLink {label} Settings"
            sign(name, pane, workflow(name, pane))

    name = "FugakuLink Enable Hotspot"
    for bundle in ("com.openfugaku.companion", "com.fujimod.companion"):
        sign(name, f"EnableHotspot-{bundle}", enable_hotspot(name, bundle))


if __name__ == "__main__":
    main()
