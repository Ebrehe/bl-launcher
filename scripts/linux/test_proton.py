import importlib.util
import os
from pathlib import Path
import shlex
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("bl_proton", Path(__file__).with_name("proton.py"))
proton = importlib.util.module_from_spec(spec)
spec.loader.exec_module(proton)


class ProtonIntegrationTests(unittest.TestCase):
    def test_native_protontricks_is_preferred(self):
        with patch.object(proton.shutil, "which", return_value="/bin/protontricks"):
            self.assertEqual(proton.protontricks_command(), ["/bin/protontricks"])

    def test_flatpak_installation_is_supported(self):
        with patch.object(proton.shutil, "which", side_effect=[None, "/bin/flatpak"]), patch.object(
            proton.subprocess, "run", return_value=subprocess.CompletedProcess([], 0)
        ):
            self.assertEqual(proton.protontricks_command(), ["/bin/flatpak", "run", proton.FLATPAK_ID])

    def test_missing_protontricks_is_actionable(self):
        with patch.object(proton.shutil, "which", return_value=None):
            with self.assertRaisesRegex(RuntimeError, "Install Protontricks"):
                proton.protontricks_command()

    def test_executable_paths_are_shell_quoted(self):
        with tempfile.TemporaryDirectory(prefix="BL Launcher ") as directory:
            executable = Path(directory) / "launcher $(do-not-run).exe"
            executable.touch()
            command = proton.launch_command(["protontricks"], executable)
            self.assertEqual(command[-1], "1238820")
            self.assertEqual(shlex.split(command[-2]), ["$WINE", str(executable)])

    def test_missing_launcher_does_not_invoke_wine(self):
        with tempfile.TemporaryDirectory() as directory:
            with self.assertRaisesRegex(RuntimeError, "Launcher not found"):
                proton.launch_command(["protontricks"], Path(directory) / "absent.exe")

    def test_setup_uses_the_selected_protons_recipe(self):
        with tempfile.TemporaryDirectory(prefix="custom Proton ") as directory:
            root = Path(directory)
            recipe = root / "protonfixes/winetricks"
            recipe.parent.mkdir()
            recipe.write_text("w_metadata webview2 dlls")
            response = subprocess.CompletedProcess([], 0, stdout=f"__BL_PROTON__{root}\n")
            with patch.object(proton.subprocess, "run", return_value=response):
                command, env = proton.setup_webview(["protontricks"], {})
            self.assertEqual(command, ["protontricks", "1238820", "webview2"])
            self.assertEqual(env["WINETRICKS"], str(recipe))

    def test_setup_preserves_an_explicit_winetricks(self):
        with patch.object(proton.subprocess, "run") as run:
            _, env = proton.setup_webview(["protontricks"], {"WINETRICKS": "/custom/winetricks"})
            run.assert_not_called()
            self.assertEqual(env["WINETRICKS"], "/custom/winetricks")

    def test_flatpak_uses_its_own_runtime(self):
        with patch.object(proton.subprocess, "run") as run:
            command, env = proton.setup_webview(["flatpak", "run", proton.FLATPAK_ID], {})
            run.assert_not_called()
            self.assertNotIn("WINETRICKS", env)
            self.assertEqual(command[-2:], ["1238820", "webview2"])

    def test_steam_uses_the_active_prefix_and_preserves_game_arguments(self):
        with tempfile.TemporaryDirectory(prefix="Steam library ") as directory:
            data = Path(directory) / "steamapps/compatdata/1238820"
            prefix = data / "pfx"
            client = prefix / "drive_c/Program Files/Electronic Arts/EA Desktop/13.1/EA Desktop/EADesktop.exe"
            client.parent.mkdir(parents=True)
            client.touch()
            (prefix / "dosdevices").mkdir()
            (prefix / "dosdevices/c:").symlink_to("../drive_c")
            (prefix / "system.reg").write_text(
                '@="\\"C:\\\\Program Files\\\\Electronic Arts\\\\EA Desktop\\\\13.1\\\\EA Desktop\\\\EASteamLauncher.exe\\" \\"%1\\""\n'
            )
            original = ["reaper", "--", "/runtime/_v2-entry-point", "--verb=waitforexitandrun",
                        "--", "/custom Proton/proton", "waitforexitandrun",
                        "steam2ea://launchgame/1238820?cmdParamsBase64=keep-me"]
            env = {"STEAM_COMPAT_DATA_PATH": str(data), "OTHER_SETTING": "keep"}
            command, result_env = proton.steam_command(original, env)
            self.assertEqual(command[3], "--verb=run")
            self.assertEqual(command[6], "run")
            self.assertEqual(command[-1], original[-1])
            self.assertEqual(original[3], "--verb=waitforexitandrun")
            self.assertEqual(result_env["OTHER_SETTING"], "keep")
            self.assertNotIn("PROTON_REMOTE_DEBUG_CMD", env)
            self.assertEqual(shlex.split(result_env["PROTON_REMOTE_DEBUG_CMD"]), [str(client)])

    def test_steam_mode_requires_steams_prefix(self):
        with self.assertRaisesRegex(RuntimeError, "Steam launch options"):
            proton.steam_command(["proton", "run", "game"], {})


if __name__ == "__main__":
    unittest.main()
