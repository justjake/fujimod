"""Generate and sign the reusable Fujimod iPhone shortcut on macOS.

Run with --test to check command dispatch without signing.
"""

import argparse
import plistlib
import subprocess
import tempfile
import unittest
import uuid
from pathlib import Path

RESOURCES = Path(__file__).resolve().parent / "Resources"
NAME = "Fujimod iPhone"
COMMANDS = {
    "wifi": "Wi-Fi Settings",
    "hotspot": "Personal Hotspot Settings",
    "enable": "Enable Personal Hotspot",
    "restart": "Restart Personal Hotspot",
    "recovery": "Open Hotspot and Return",
}


def action(identifier: str, **parameters) -> dict:
    return {
        "WFWorkflowActionIdentifier": "is.workflow.actions." + identifier,
        "WFWorkflowActionParameters": {"UUID": str(uuid.uuid4()).upper(), **parameters},
    }


def attachment(**value) -> dict:
    return {"WFSerializationType": "WFTextTokenAttachment", "Value": value}


def open_url(url: str) -> list[dict]:
    source = action("url", WFURLActionURL=url)
    return [source, action("openurl", WFInput=attachment(
        OutputName="URL", OutputUUID=source["WFWorkflowActionParameters"]["UUID"], Type="ActionOutput"))]


def command_actions(command: str) -> list[dict]:
    if command in ("wifi", "hotspot", "recovery"):
        pane = "WiFi" if command == "wifi" else "PersonalHotspot"
        actions = open_url(f"settings-navigation://com.apple.Settings.{pane}")
        if command == "recovery":
            actions += [action("delay", WFDelayTime=1), *open_url("fujimod://camera")]
        return actions
    if command == "enable":
        return [action("personalhotspot.set", state=True)]
    if command == "restart":
        return [action("personalhotspot.set", state=False), action("delay", WFDelayTime=1),
                action("personalhotspot.set", state=True)]
    raise ValueError(command)


def workflow() -> bytes:
    actions = []
    # A recognized text command executes without showing the manual chooser.
    for command in COMMANDS:
        group = str(uuid.uuid4()).upper()
        actions += [action("conditional", GroupingIdentifier=group, WFControlFlowMode=0,
                           WFInput={"Type": "Variable", "Variable": attachment(Type="ExtensionInput")}, WFCondition=4,
                           WFConditionalActionString=command),
                    *command_actions(command), action("nothing"), action("exit"),
                    action("conditional", GroupingIdentifier=group, WFControlFlowMode=2)]
    group = str(uuid.uuid4()).upper()
    actions.append(action("choosefrommenu", GroupingIdentifier=group, WFControlFlowMode=0,
                          WFMenuPrompt=NAME, WFMenuItems=list(COMMANDS.values())))
    for command, label in COMMANDS.items():
        actions += [action("choosefrommenu", GroupingIdentifier=group, WFControlFlowMode=1,
                           WFMenuItemTitle=label), *command_actions(command)]
    actions += [action("choosefrommenu", GroupingIdentifier=group, WFControlFlowMode=2), action("nothing")]
    return plistlib.dumps({
        "WFWorkflowName": NAME,
        "WFWorkflowClientVersion": "2600",
        "WFWorkflowMinimumClientVersion": 900,
        "WFWorkflowMinimumClientVersionString": "900",
        "WFWorkflowIcon": {"WFWorkflowIconGlyphNumber": 59511, "WFWorkflowIconStartColor": 463140863},
        "WFWorkflowTypes": [],
        "WFWorkflowInputContentItemClasses": ["WFStringContentItem"],
        "WFWorkflowHasShortcutInputVariables": True,
        "WFWorkflowImportQuestions": [],
        "WFWorkflowActions": actions,
    }, fmt=plistlib.FMT_BINARY)


def sign(data: bytes) -> None:
    with tempfile.TemporaryDirectory() as directory:
        source = Path(directory) / f"{NAME}.shortcut"
        source.write_bytes(data)
        signed = Path(directory) / "iPhone.generated.shortcut"
        subprocess.run(["shortcuts", "sign", "--mode", "anyone", "--input", source, "--output", signed], check=True)
        (RESOURCES / signed.name).write_bytes(signed.read_bytes())


class WorkflowTests(unittest.TestCase):
    def test_dispatch_and_manual_menu(self):
        data = plistlib.loads(workflow())
        self.assertTrue(data["WFWorkflowHasShortcutInputVariables"])
        actions = data["WFWorkflowActions"]
        identifiers = [a["WFWorkflowActionParameters"]["UUID"] for a in actions]
        self.assertEqual(len(identifiers), len(set(identifiers)))
        conditions = [a["WFWorkflowActionParameters"] for a in actions
                      if a["WFWorkflowActionIdentifier"].endswith(".conditional")
                      and a["WFWorkflowActionParameters"]["WFControlFlowMode"] == 0]
        self.assertEqual([p["WFConditionalActionString"] for p in conditions], list(COMMANDS))
        for p in conditions:
            self.assertEqual(p["WFInput"], {"Type": "Variable", "Variable": attachment(Type="ExtensionInput")})
            self.assertEqual(p["WFCondition"], 4)  # Text “is”
        menus = [a["WFWorkflowActionParameters"] for a in actions
                 if a["WFWorkflowActionIdentifier"].endswith(".choosefrommenu")]
        self.assertEqual(menus[0]["WFMenuItems"], list(COMMANDS.values()))
        self.assertEqual([p["WFMenuItemTitle"] for p in menus[1:-1]], list(COMMANDS.values()))
        # Every command stops before the chooser; all control-flow groups balance.
        self.assertEqual(sum(a["WFWorkflowActionIdentifier"].endswith(".exit") for a in actions), 5)
        stack = []
        for a in actions:
            p = a["WFWorkflowActionParameters"]
            if "WFControlFlowMode" not in p:
                continue
            if p["WFControlFlowMode"] == 0:
                stack.append(p["GroupingIdentifier"])
            else:
                self.assertEqual(stack[-1], p["GroupingIdentifier"])
                if p["WFControlFlowMode"] == 2:
                    stack.pop()
        self.assertEqual(stack, [])

    def test_recovery_and_restart_order(self):
        recovery = command_actions("recovery")
        self.assertEqual([a["WFWorkflowActionIdentifier"].rsplit(".", 1)[-1] for a in recovery],
                         ["url", "openurl", "delay", "url", "openurl"])
        self.assertEqual(recovery[0]["WFWorkflowActionParameters"]["WFURLActionURL"],
                         "settings-navigation://com.apple.Settings.PersonalHotspot")
        self.assertEqual(recovery[2]["WFWorkflowActionParameters"]["WFDelayTime"], 1)
        self.assertEqual(recovery[3]["WFWorkflowActionParameters"]["WFURLActionURL"], "fujimod://camera")
        restart = command_actions("restart")
        self.assertFalse(restart[0]["WFWorkflowActionParameters"]["state"])
        self.assertEqual(restart[1]["WFWorkflowActionParameters"]["WFDelayTime"], 1)
        self.assertTrue(restart[2]["WFWorkflowActionParameters"]["state"])
        self.assertEqual(command_actions("enable")[0]["WFWorkflowActionParameters"]["state"], True)
        self.assertEqual(command_actions("wifi")[0]["WFWorkflowActionParameters"]["WFURLActionURL"],
                         "settings-navigation://com.apple.Settings.WiFi")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test", action="store_true")
    args = parser.parse_args()
    if args.test:
        unittest.main(argv=[__file__])
    else:
        sign(workflow())
        for obsolete in ("WiFi", "PersonalHotspot", "HotspotRecovery",
                         "EnableHotspot-com.openfugaku.companion", "EnableHotspot-com.fujimod.companion"):
            (RESOURCES / f"{obsolete}.generated.shortcut").unlink(missing_ok=True)


if __name__ == "__main__":
    main()
