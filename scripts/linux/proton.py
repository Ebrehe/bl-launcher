#!/usr/bin/env python3
"""Run the Windows launcher in Steam's BF3 prefix, or prepare its WebView2."""
import argparse
import ntpath
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys

APP_ID = "1238820"
FLATPAK_ID = "com.github.Matoking.protontricks"


def protontricks_command():
    native = shutil.which("protontricks")
    if native:
        return [native]
    flatpak = shutil.which("flatpak")
    if flatpak and subprocess.run(
        [flatpak, "info", FLATPAK_ID], stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL, check=False,
    ).returncode == 0:
        return [flatpak, "run", FLATPAK_ID]
    raise RuntimeError("Install Protontricks (distribution package or Flathub) first.")


def run_command(protontricks, command):
    # Protontricks sets WINEPREFIX, WINE and STEAM_APP_PATH for this game.
    return [*protontricks, "-c", command, APP_ID]


def setup_webview(protontricks, environ):
    environ = dict(environ)
    # Native distributions may ship an older Winetricks without webview2.
    # Prefer the selected Proton's bundled recipe if it provides that verb.
    # Flatpak manages its own Winetricks and filesystem permissions.
    if "run" not in protontricks and not environ.get("WINETRICKS"):
        result = subprocess.run(
            run_command(protontricks, 'printf "__BL_PROTON__%s\\n" "$PROTON_PATH"'),
            capture_output=True, text=True, check=False, env=environ,
        )
        for line in result.stdout.splitlines():
            if not line.startswith("__BL_PROTON__"):
                continue
            root = Path(line.removeprefix("__BL_PROTON__"))
            for relative in ("protonfixes/winetricks", "protonfixes/files/bin/winetricks"):
                recipe = root / relative
                if recipe.is_file() and "w_metadata webview2 " in recipe.read_text(errors="replace"):
                    environ["WINETRICKS"] = str(recipe)
                    break
    return [*protontricks, APP_ID, "webview2"], environ


def ea_desktop(prefix):
    registry = (prefix / "system.reg").read_text(errors="replace")
    for line in registry.splitlines():
        if "EASteamLauncher.exe" not in line:
            continue
        decoded = line.replace("\\\\", "\\").replace('\\"', '"')
        match = re.search(r'([A-Za-z]:\\[^"\r\n]*\\EASteamLauncher\.exe)', decoded)
        if not match:
            continue
        windows_path = ntpath.join(ntpath.dirname(match[1]), "EADesktop.exe")
        drive, path = ntpath.splitdrive(windows_path)
        candidate = prefix / "dosdevices" / drive.lower() / Path(*path.lstrip("\\").split("\\"))
        if candidate.is_file():
            return candidate.resolve()
    raise RuntimeError("EA Desktop not found in BF3's prefix. Start BF3 from Steam once to install it.")


def steam_command(command, environ):
    if not command:
        raise RuntimeError("Pass Steam's %command% after --steam-command.")
    data = environ.get("STEAM_COMPAT_DATA_PATH")
    if not data:
        raise RuntimeError("--steam-command must run from BF3's Steam launch options.")
    environ = dict(environ)
    # Start the client directly: EALauncher's helper chain can fail under Wine.
    environ["PROTON_REMOTE_DEBUG_CMD"] = shlex.join([str(ea_desktop(Path(data) / "pfx"))])
    command = list(command)
    for i, arg in enumerate(command):
        if arg == "--verb=waitforexitandrun":
            command[i] = "--verb=run"
        elif Path(arg).name == "proton" and i + 1 < len(command):
            if command[i + 1] == "waitforexitandrun":
                command[i + 1] = "run"
    return command, environ


def launch_command(protontricks, executable):
    executable = executable.expanduser().resolve()
    if not executable.is_file():
        raise RuntimeError(f"Launcher not found: {executable}. Pass --exe /path/to/bl-native.exe.")
    return run_command(protontricks, '"$WINE" ' + shlex.quote(str(executable)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    default_exe = Path(__file__).resolve().parents[2] / "native/target/x86_64-pc-windows-msvc/release/bl-native.exe"
    parser.add_argument("--exe", type=Path, default=default_exe)
    parser.add_argument("--setup-webview", action="store_true")
    parser.add_argument("--steam-command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    environ = dict(os.environ)
    if args.steam_command is not None:
        if args.setup_webview:
            parser.error("--setup-webview and --steam-command cannot be combined")
        command, environ = steam_command(args.steam_command, environ)
    else:
        protontricks = protontricks_command()
        if args.setup_webview:
            command, environ = setup_webview(protontricks, environ)
        else:
            command = launch_command(protontricks, args.exe)
    os.execvpe(command[0], command, environ)


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError) as error:
        sys.exit(str(error))
