"""Preview Companion's editable AppIcon.icon with Xcode 27's Icon Composer.

Run python3 app_icon.py to export all appearances under build/icons.
To explore a palette, supply two sRGB hex stops per gradient. For example,
this recreates Oxblood Glass in build/icons/Study.icon:

python3 app_icon.py --background ac0000 380000 --sky 570000 ce2525 --mountain ad0202 4b0000

The app builds directly from AppIcon.icon. Edit it in Icon Composer to change
the shipping design. The study and preview images are disposable.
"""

import argparse
import json
import re
import shutil
import subprocess
from pathlib import Path
from xml.etree import ElementTree as ET

ROOT = Path(__file__).resolve().parent
SOURCE = ROOT / "AppIcon.icon"
OUTPUT = ROOT / "build" / "icons"
MODES = ("Default", "Dark", "ClearLight", "ClearDark", "TintedLight", "TintedDark")


def hex_color(value: str) -> str:
    if not re.fullmatch("[0-9a-fA-F]{6}", value):
        raise argparse.ArgumentTypeError("Expected six sRGB hex digits")
    return value


def dim(color: str, factor: float) -> bytes:
    return bytes(round(channel * factor) for channel in bytes.fromhex(color))


def study(background: list[str], sky: list[str], mountain: list[str]) -> Path:
    project = OUTPUT / "Study.icon"
    shutil.copytree(SOURCE, project, dirs_exist_ok=True)
    manifest = project / "icon.json"
    icon = json.loads(manifest.read_text())
    for fill in icon["fill-specializations"]:
        factor = 0.53 if fill.get("appearance") == "dark" else 1
        fill["value"]["linear-gradient"] = [
            "extended-srgb:" + ",".join(f"{v / 255:.6f}" for v in dim(c, factor)) + ",1"
            for c in background
        ]
    manifest.write_text(json.dumps(icon, indent=2) + "\n")

    ET.register_namespace("", "http://www.w3.org/2000/svg")
    for prefix, factor in [("", 1), ("Night", 0.62)]:
        for name in ("Core", "Viewfinder"):
            path = project / "Assets" / f"{prefix}{name}.svg"
            svg = ET.parse(path)
            gradients = {"sky": [dim(c, factor) for c in sky]}
            if name == "Core":
                gradients["rock"] = [dim(c, 0.32) for c in mountain]
            for key, colors in gradients.items():
                stops = svg.findall(f".//*[@id='{key}']/{{*}}stop")
                for stop, color in zip(stops, colors, strict=True):
                    stop.set("stop-color", "#" + color.hex())
            svg.write(path, encoding="utf-8")
    return project


def render(project: Path) -> None:
    developer = subprocess.check_output(["xcode-select", "-p"], text=True).strip()
    tool = (
        Path(developer).parent
        / "Applications/Icon Composer.app/Contents/Executables/ictool"
    )
    if not tool.is_file():
        raise SystemExit(f"Select Xcode 27 with Icon Composer. Missing {tool}")
    for platform, sizes in [("iOS", (180, 512, 1024)), ("macOS", (32, 128, 512, 1024))]:
        for mode in MODES:
            tint = (
                ["--tint-color", "0.48", "--tint-strength", "0.55"]
                if mode.startswith("Tinted")
                else []
            )
            for size in sizes:
                file = OUTPUT / f"{project.stem}-{platform}-{mode}-{size}.png"
                subprocess.run(
                    [
                        tool,
                        project,
                        "--export-image",
                        "--output-file",
                        file,
                        "--platform",
                        platform,
                        "--rendition",
                        mode,
                        "--width",
                        str(size),
                        "--height",
                        str(size),
                        "--scale",
                        "1",
                        "--design-generation",
                        "27",
                        *tint,
                    ],
                    check=True,
                    stdout=subprocess.DEVNULL,
                )


def main() -> None:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    for flag in ("--background", "--sky", "--mountain"):
        parser.add_argument(flag, type=hex_color, nargs=2, metavar=("TOP", "BOTTOM"))
    args = parser.parse_args()
    palette = (args.background, args.sky, args.mountain)
    if any(palette) and not all(palette):
        parser.error("Specify --background, --sky and --mountain together")
    OUTPUT.mkdir(parents=True, exist_ok=True)
    render(study(*palette) if all(palette) else SOURCE)


if __name__ == "__main__":
    main()
