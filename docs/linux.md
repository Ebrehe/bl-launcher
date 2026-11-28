# Linux / Steam / Proton

BL Launcher is a **Windows executable**, including on Linux. These instructions
run it with the Proton version and Wine prefix belonging to the Steam copy of
Battlefield 3 (AppID `1238820`). They do not install a separate Windows Steam or
move your game, EA account, saves, or existing prefix.

Campaign launch, login, fonts, HUD fix installation and Steam Stop were tested
on one Linux installation with Proton CachyOS 11. Other distributions and Proton
versions need runtime testing. The helper avoids distribution-specific package
commands, Steam library paths, usernames and service managers. Native
Protontricks and Flathub Protontricks are supported by the command builder tests;
this is not a claim of end-to-end testing on every distribution.

## Requirements

- The Steam version of BF3, launched at least once so EA App is installed.
- A working EA App login and BF3 entitlement in that game's prefix.
- Python 3.9 or newer.
- [Protontricks](https://github.com/Matoking/protontricks#installation), installed
  through your distribution or as `com.github.Matoking.protontricks` on Flathub.
- A patched `bl-native.exe`, downloaded from a release that includes these fixes
  or built from this source. See cross-compilation below.

Use the same Linux account that runs Steam. Keep Steam open. With Flatpak,
Protontricks must have permission to read your Steam library and the directory
containing `bl-native.exe`; see the Protontricks documentation for filesystem
permissions. External libraries and paths containing spaces are supported.

## Launch

From the repository root:

```sh
python3 scripts/linux/proton.py --exe "/path/to/bl-native.exe"
```

The helper asks Protontricks to select BF3's prefix and configured Proton. It
does not assume `~/.steam`, a particular library mount or a specific Proton
distribution. The cross-compiled executable described below is the default when
`--exe` is omitted.

Sign in to EA App if needed, then choose **Sign in** in BL Launcher. First-time
authentication can require a keyboard, including for multifactor authentication.
The launcher stores its own encrypted Battlelog session inside the prefix.

## Sign-in window flashes and closes

The main UI does not use a WebView, but the login window needs **Microsoft Edge
WebView2 Runtime inside BF3's prefix**. A browser installed on the Linux host
does not supply it. Close the launcher and BF3, keep Steam open, then run:

```sh
python3 scripts/linux/proton.py --setup-webview
```

This invokes the Winetricks `webview2` recipe through Protontricks. With native
Protontricks, it prefers the selected Proton's bundled Winetricks when that copy
provides the recipe; an explicit `WINETRICKS` environment variable takes
precedence. Flatpak uses its own Winetricks. If the verb is unavailable, update
Winetricks/Protontricks using its installation method. Let the recipe manage
Wine's WebView2-specific settings; changing the whole prefix's Windows version
is not required by these instructions.

Reopen the launcher and sign in. Initialization errors are shown in the launcher
and saved in `%LOCALAPPDATA%\com.bl.launcher.native\login-error.txt`, without
logging account cookies. Missing runtime, failed window creation, cancellation,
and expired remembered login are reported separately.

## Fonts, game folder and HUD fix

The patched launcher bundles text and monochrome symbol fonts. Segoe UI is used
when present, with bundled fallbacks otherwise. Font aliases and downloading
Microsoft fonts are unnecessary for the patched executable.

The game folder is read from the Wine registry, falling back to the Steam paths
provided by Proton/Protontricks. An explicit folder in Settings takes priority.
If needed, use **Steam → BF3 → Properties → Installed Files → Browse**, and enter
that directory in **Settings → Battlefield 3 folder → Use**. Wine's `Z:` drive
normally maps the host filesystem: `/some/library/Battlefield 3` becomes
`Z:\some\library\Battlefield 3`. Do not enter your Steam library root or the
`bf3.exe` filename itself.

The HUD fix requires `bf3.exe` **1.6.0.0**. The launcher reads the executable's
fixed version resource through Win32, without requiring PowerShell. Close BF3
before installing. A GitHub API `403`/`429` uses the project's public release
page as a fallback; if both requests fail, the error includes both failures.
When that fallback is used, the release tag is known but its asset timestamp is
not. Updates can compare tags and refresh metadata when the API is available.

PunkBuster service detection alone does not prove the game directory was found.
The launcher turns the HUD fix off when joining PunkBuster servers and restores
it for servers without PunkBuster. Keep this behavior enabled.

## Optional: keep EA App attached to Steam's game session

If Steam opens Battlelog without a usable EA App, set BF3's launch options to:

```text
python3 "/path/to/bl-launcher/scripts/linux/proton.py" --steam-command %command%
```

Save your existing options first and combine them deliberately rather than
overwriting unrelated settings. The helper discovers EA Desktop from BF3's
active prefix, starts it directly as a Proton auxiliary process, and changes
`waitforexitandrun` to `run` so a persistent EA service cannot block startup.
It preserves Steam's runtime/reaper and game arguments. **Stop** in Steam ends
the processes belonging to that session. Closing only the BF3 window can leave
the EA client running.

On its own, this keeps the stock BF3/Battlelog startup. To make Steam's Play
button open BL Launcher instead, see the next section. That does not need this
helper: combined with it, Play also opens the EA App. Clear the added launch option to undo the optional helper; no registry
rewrite or extra service is installed.

## Play in Steam opens BL Launcher

Start BL Launcher with the launch command above. Then use **Settings → Open
from Steam → Turn on**. Under Proton, this switch configures the Linux Steam
client:

- It finds Steam through the path Proton passes, `~/.steam/root`,
  `~/.local/share/Steam` or Flatpak's Steam folder. It then reads the signed-in
  account's `localconfig.vdf`.
- It writes `bl-launcher-steam.sh` to the launcher's settings folder in BF3's
  prefix (`%LOCALAPPDATA%\com.bl.launcher.native`).
- It puts `sh "<script>" "<bl-native.exe>"` right before `%command%` in BF3's
  launch options. Your other launch options keep their place.
- Steam rewrites that file when it exits. The launcher closes Steam
  (`steam://exit`), changes the file, and starts Steam again. Inside Steam's
  runtime container (Protontricks), it starts Steam through the desktop portal;
  otherwise it runs `steam -silent`. If Steam does not start again, open it
  yourself.

On Play, the script replaces the EA App's `steam2ea://` link with
`bl-native.exe`. Proton then opens BL Launcher in BF3's prefix, inside Steam's
game session. Game starts that come through Steam keep their command. Both use
Proton's `run` verb, so they do not wait for an open launcher or EA App to exit.
When you join a server and the EA App is not running, the launcher starts
`EADesktop.exe` directly. Keep `bl-native.exe` where it was when you turned the
switch on.

When Steam itself started the launcher (Play), closing Steam would also close
the launcher, so the switch is disabled. Exit Steam, start the launcher with
the launch command, and change the switch there. To undo the change without the
launcher, remove the `sh "…/bl-launcher-steam.sh" "…"` part from BF3's launch
options in Steam. Flatpak Steam is not tested.

## Controllers and Gamescope

The launcher already supports XInput controllers: D-pad selects servers, Start
joins, LB/RB change sections, Y refreshes, and sticks/triggers move or scroll.
Steam Input may be needed to expose other controllers as XInput. Input is only
processed while the launcher is in the foreground.

Run the launcher and Steam/EA App in the same graphical session. If Steam is
already inside Gamescope, avoid wrapping the game in a second Gamescope. Complete
the first login on the desktop before testing a controller-only session. Verify
focus when moving between launcher and game, and use Steam Stop to test cleanup.
Gamescope/controller operation across distributions is not yet validated here.

## Cross-compile the Windows executable on Linux

Install stable Rust with rustup and LLVM tools (`clang-cl`, `lld-link`,
`llvm-lib`, `llvm-rc`) using your distribution's packages. Then:

```sh
rustup target add x86_64-pc-windows-msvc
cargo install --locked cargo-xwin
cd native
XWIN_ARCH=x86_64 cargo xwin build --locked --release --target x86_64-pc-windows-msvc
```

[cargo-xwin](https://github.com/rust-cross/cargo-xwin) downloads/caches Microsoft's
CRT and Windows SDK; see its prerequisites and licensing. The output is
`native/target/x86_64-pc-windows-msvc/release/bl-native.exe` relative to the
repository root. Keep the application closed when replacing the executable.

This command builds without the optional private-server Steam tunnel. Campaign,
Battlelog servers and the HUD tools do not need that tunnel; the Private page's
relay feature is not included in this build. The older Tauri implementation is
not the target of these fixes.

## Checks

From the repository root:

```sh
python3 -m unittest discover -s scripts/linux -p 'test_*.py' -v
cargo test --locked --manifest-path native/Cargo.toml -- tools::tests steam::
```

Run the Rust command on Windows, or build/run the Windows tests with cargo-xwin
and Wine as documented by cargo-xwin. Python tests use temporary prefixes and
mock commands; they do not install software or change the real game. A useful
runtime smoke test is: login, list servers, open campaign, read version, install
and remove HUD fix with BF3 closed, and verify Steam Stop closes EA App.
