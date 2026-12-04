#!/usr/bin/env python3
"""Install gloamy-desktop binary, hicolor icons, and XDG .desktop launcher."""

from __future__ import annotations

import argparse
import os
import pathlib
import shutil
import subprocess
import sys

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
RELEASE_BIN = REPO_ROOT / "src-tauri" / "target" / "release" / "gloamy-desktop"
DESKTOP_TEMPLATE = REPO_ROOT / "packaging" / "linux" / "org.averyfreeman.gloamy.desktop"
ICONS_DIR = REPO_ROOT / "src-tauri" / "icons"

ICON_MAP = {
    "32x32": ICONS_DIR / "32x32.png",
    "128x128": ICONS_DIR / "128x128.png",
    "256x256": ICONS_DIR / "128x128@2x.png",
}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--force",
        action="store_true",
        help="Overwrite an existing org.averyfreeman.gloamy.desktop file",
    )
    args = parser.parse_args()

    home = pathlib.Path.home()
    local_bin = home / ".local" / "bin"
    apps_dir = pathlib.Path(os.environ.get("XDG_DATA_HOME", home / ".local" / "share")) / "applications"
    icons_base = pathlib.Path(os.environ.get("XDG_DATA_HOME", home / ".local" / "share")) / "icons" / "hicolor"

    if not RELEASE_BIN.is_file():
        print(
            f"[ERROR] Built binary not found at {RELEASE_BIN}. Run `pnpm tauri:build --no-bundle` first.",
            file=sys.stderr,
        )
        return 1

    local_bin.mkdir(parents=True, exist_ok=True)
    target_bin = local_bin / "gloamy-desktop"
    shutil.copy2(RELEASE_BIN, target_bin)
    target_bin.chmod(0o755)
    print(f"Installed binary: {target_bin}")

    for size, src_icon in ICON_MAP.items():
        if src_icon.is_file():
            dest_dir = icons_base / size / "apps"
            dest_dir.mkdir(parents=True, exist_ok=True)
            dest_icon = dest_dir / "org.averyfreeman.gloamy.png"
            shutil.copy2(src_icon, dest_icon)
            print(f"Installed icon ({size}): {dest_icon}")

    apps_dir.mkdir(parents=True, exist_ok=True)
    target_desktop = apps_dir / "org.averyfreeman.gloamy.desktop"
    if target_desktop.exists() and not args.force:
        print(f"Keeping existing desktop entry: {target_desktop}")
    else:
        content = DESKTOP_TEMPLATE.read_text().replace(
            "Exec=gloamy-desktop", f"Exec={target_bin}"
        )
        target_desktop.write_text(content)
        target_desktop.chmod(0o644)
        print(f"Installed desktop entry: {target_desktop}")

    for tool, tool_args in (
        ("update-desktop-database", [str(apps_dir)]),
        ("gtk-update-icon-cache", ["-f", "-t", str(icons_base)]),
    ):
        exe = shutil.which(tool)
        if exe:
            subprocess.run([exe, *tool_args], check=False)

    return 0


if __name__ == "__main__":
    sys.exit(main())
