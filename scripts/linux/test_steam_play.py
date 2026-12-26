"""Tests for the script BL Launcher writes for "Open from Steam" with Linux Steam."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[2] / "native/src/steam/bl-launcher-steam.sh"
EXE = "/games/BL Launcher/bl-native.exe"
PROTON = "/steam/compatibilitytools.d/Proton 11/proton"
PLAY = "steam2ea://launchgame/1238820?platform=steam&theme=bf3"
# Stands in for Steam's runtime entry point: prints the command it was given.
PRINT = [sys.executable, "-c", "import json, sys; print(json.dumps(sys.argv[1:]))"]


def run(command, exe=EXE):
    result = subprocess.run(
        ["sh", str(SCRIPT), exe, *PRINT, *command],
        capture_output=True, text=True, check=True,
    )
    return json.loads(result.stdout)


class SteamPlayScriptTests(unittest.TestCase):
    def test_play_opens_the_launcher_with_the_run_verb(self):
        command = ["--verb=waitforexitandrun", "--", PROTON, "waitforexitandrun", PLAY]
        self.assertEqual(run(command), ["--verb=run", "--", PROTON, "run", EXE])

    def test_play_drops_the_game_arguments(self):
        command = ["--verb=waitforexitandrun", "--", PROTON, "waitforexitandrun", PLAY, "-noBorder"]
        self.assertEqual(run(command), ["--verb=run", "--", PROTON, "run", EXE])

    def test_play_after_another_wrapper_changed_the_verb(self):
        command = ["--verb=run", "--", PROTON, "run", PLAY]
        self.assertEqual(run(command), ["--verb=run", "--", PROTON, "run", EXE])

    def test_game_start_keeps_its_command(self):
        for game in (
            [PLAY.replace("theme=bf3", "theme=bf3&cmdParamsBase64=LXdlYk1vZGU=")],
            ["/games/Battlefield 3/bf3.exe", "-webMode", "MP", "-requestState", "State_ClaimReservation"],
        ):
            command = ["--verb=waitforexitandrun", "--", PROTON, "waitforexitandrun", *game]
            self.assertEqual(run(command), ["--verb=run", "--", PROTON, "run", *game])

    def test_command_without_proton_is_unchanged(self):
        command = ["/games/native-game", PLAY, "it's \"quoted\" $HOME"]
        self.assertEqual(run(command), command)

    def test_script_alone_uses_exe_next_to_it(self):
        with tempfile.TemporaryDirectory() as folder:
            script = Path(folder) / "bl-launcher-steam.sh"
            shutil.copy(SCRIPT, script)
            exe = str(Path(folder).resolve() / "bl-native.exe")
            command = ["--verb=waitforexitandrun", "--", PROTON, "waitforexitandrun", PLAY]
            result = subprocess.run(
                ["sh", str(script), *PRINT, *command],
                capture_output=True, text=True, check=True,
            )
            self.assertEqual(json.loads(result.stdout), ["--verb=run", "--", PROTON, "run", exe])

    def test_script_alone_from_the_game_directory(self):
        with tempfile.TemporaryDirectory() as folder:
            shutil.copy(SCRIPT, Path(folder) / "bl-launcher-steam.sh")
            exe = str(Path(folder).resolve() / "bl-native.exe")
            command = ["--verb=waitforexitandrun", "--", PROTON, "waitforexitandrun", PLAY]
            result = subprocess.run(
                ["sh", "./bl-launcher-steam.sh", *PRINT, *command],
                cwd=folder, capture_output=True, text=True, check=True,
            )
            self.assertEqual(json.loads(result.stdout), ["--verb=run", "--", PROTON, "run", exe])

    def test_arguments_keep_spaces_and_shell_characters(self):
        exe = "/games/odd $(dir) `x`/bl-native.exe"
        command = ["--verb=waitforexitandrun", "--", PROTON, "waitforexitandrun", PLAY]
        self.assertEqual(run(command, exe), ["--verb=run", "--", PROTON, "run", exe])


if __name__ == "__main__":
    unittest.main()
