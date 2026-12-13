"""Build and open a local Design Studio session with the generated Swift types."""

import json
import os
import re
import subprocess
import sys
from pathlib import Path


def run(*args: str) -> None:
    subprocess.run(args, check=True)


def simulator() -> str:
    if udid := os.environ.get("UDID"):
        return udid
    devices = json.loads(
        subprocess.check_output([
            "xcrun",
            "simctl",
            "list",
            "devices",
            "available",
            "-j",
        ])
    )["devices"]
    phones: list[tuple[bool, tuple[int, int], str]] = []
    for runtime, entries in devices.items():
        # Device-specific runtimes can append a suffix such as "-iPhone19-4".
        match = re.search(r"\.iOS-(\d+)-(\d+)", runtime)
        if not match or int(match[1]) < 18:
            continue
        version = (int(match[1]), int(match[2]))
        for device in entries:
            if ".iPhone-" in device["deviceTypeIdentifier"]:
                phones.append((device["state"] == "Booted", version, device["udid"]))
    if not phones:
        sys.exit("Install an iOS 18 or later iPhone simulator in Xcode, or set UDID.")
    return max(phones)[2]


def main(platform: str, *, testing: bool = False) -> None:
    os.chdir(Path(__file__).resolve().parent)
    ios = platform == "ios"
    udid = simulator() if ios else ""
    if ios:
        run("rustup", "target", "add", "aarch64-apple-ios-sim")
        run("xcrun", "simctl", "bootstatus", udid, "-b")
    run("./generate.sh")
    destination = (
        f"platform=iOS Simulator,id={udid}" if ios else "platform=macOS,arch=arm64"
    )
    output = Path("build/DerivedData").resolve()
    run(
        "xcodebuild",
        "-quiet",
        "-scheme",
        "Companion" if ios else "CompanionMac",
        "-destination",
        destination,
        "-configuration",
        "Debug",
        "-jobs",
        "2",
        "-derivedDataPath",
        str(output),
        "CODE_SIGN_IDENTITY=-",
        "-parallel-testing-enabled",
        "NO",
        "test" if testing and ios else "build",
    )
    if testing:
        return
    products = output / "Build/Products"
    args = ["-Studio", os.environ.get("STUDIO", "success")]
    if ios:
        run(
            "xcrun",
            "simctl",
            "install",
            udid,
            str(products / "Debug-iphonesimulator/FujiMod.app"),
        )
        # Xcode can run headless simulators without the Simulator GUI.
        if (
            subprocess.run(["open", "-Ra", "Simulator"], capture_output=True).returncode
            == 0
        ):
            run("open", "-a", "Simulator", "--args", "-CurrentDeviceUDID", udid)
        run(
            "xcrun",
            "simctl",
            "launch",
            "--terminate-running-process",
            udid,
            "com.fujimod.companion",
            *args,
        )
    else:
        run("open", "-n", str(products / "Debug/FujiMod.app"), "--args", *args)


if __name__ == "__main__":
    if sys.argv[1] == "test":
        main("ios", testing=True)
        main("mac", testing=True)
    else:
        main(sys.argv[1])
