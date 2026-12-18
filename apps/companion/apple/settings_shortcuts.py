"""Reissue the two signed iOS Shortcuts with macOS Shortcuts when a route changes."""

import plistlib
import subprocess
import tempfile
import uuid
from pathlib import Path

RESOURCES = Path(__file__).resolve().parent / "Resources"


def workflow(name: str, pane: str) -> bytes:
    url_id = str(uuid.uuid4()).upper()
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
                {
                    "WFWorkflowActionIdentifier": "is.workflow.actions.url",
                    "WFWorkflowActionParameters": {
                        "UUID": url_id,
                        "WFURLActionURL": f"settings-navigation://com.apple.Settings.{pane}",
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
                # Discard the URL so Shortcuts doesn't offer it as a result.
                {
                    "WFWorkflowActionIdentifier": "is.workflow.actions.nothing",
                    "WFWorkflowActionParameters": {"UUID": str(uuid.uuid4()).upper()},
                },
            ],
        },
        fmt=plistlib.FMT_BINARY,
    )


def main() -> None:
    with tempfile.TemporaryDirectory() as directory:
        for label, pane in [("Wi-Fi", "WiFi"), ("Personal Hotspot", "PersonalHotspot")]:
            name = f"FugakuLink {label} Settings"
            source = Path(directory) / f"{name}.shortcut"
            source.write_bytes(workflow(name, pane))
            signed = Path(directory) / f"{pane}.generated.shortcut"
            subprocess.run(
                ["shortcuts", "sign", "--mode", "anyone", "--input", source, "--output", signed],
                check=True,
            )
            (RESOURCES / signed.name).write_bytes(signed.read_bytes())


if __name__ == "__main__":
    main()
