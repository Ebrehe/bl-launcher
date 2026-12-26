# Linux / Steam / Proton / Lutris

BL Launcher is a Windows executable (`bl-native.exe`) and runs inside the Wine
prefix that has Battlefield 3 and the EA App installed. On Linux that is either
Battlefield 3's Steam/Proton prefix (AppID `1238820`) or the Lutris/Wine prefix
where your EA Play copy is installed.

## Requirements

- Battlefield 3 launched once, with EA App installed and an EA login that works.
- `bl-native.exe` from a release or built as shown below.
- For the Steam setup: `bl-launcher-steam.sh`, shipped with the
  [release](https://github.com/Ebrehe/bl-launcher/releases/latest) (also in this
  repository: [`native/src/steam/bl-launcher-steam.sh`](../native/src/steam/bl-launcher-steam.sh)).

The first sign-in downloads and installs WebView2 into the prefix
automatically, with progress shown in the status line; no separate setup
script or Protontricks is needed.

## Steam (recommended)

No Wine commands and no Python are needed. Put the two files in a folder, for
example `~/Games/bl-launcher/`, and tell Steam to start BL Launcher before
Battlefield 3:

1. Extract `bl-native.exe` and `bl-launcher-steam.sh` from the release into
   `~/Games/bl-launcher/` (or any other folder; keep both files there and don't
   move the folder afterwards).
2. In Steam, right-click **Battlefield 3** → **Properties** → **Launch
   Options** and paste this, replacing `/home/<you>` with your home folder
   (write the absolute path; Steam launch options don't reliably expand `~` or
   `$HOME`):

   ```text
   sh "/home/<you>/Games/bl-launcher/bl-launcher-steam.sh" %command%
   ```

   The script starts the `bl-native.exe` next to it, so keep both files in the
   same folder. The quotes are needed if the folder contains spaces. If you
   must keep the exe elsewhere, pass its path before `%command%`:

   ```text
   sh "/path/bl-launcher-steam.sh" "/path/bl-native.exe" %command%
   ```
3. Press **Play**. Steam runs the script on the host, which starts BL Launcher
   with Battlefield 3's own Proton, inside BF3's prefix. Sign in; WebView2
   installs into that prefix on first sign-in. Pressing Play again brings the
   launcher to the front.
4. Join a server from BL Launcher as usual. Game starts that come through
   Steam (for example a server join from Battlelog) keep their arguments and
   start Battlefield 3 directly.

Settings → **Open from Steam** is not needed with this setup; the launch
option above already is the setup. On Linux that setting writes a managed copy
of the script and edits BF3's launch options, which requires closing and
restarting Steam; it only works when BL Launcher was started outside a Steam
session. To undo the launch option, remove the
`sh "…/bl-launcher-steam.sh" ` part from BF3's launch
options; your other launch options are kept. To change other launch options
later, edit them in Steam directly.

The launcher self-updates its exe in place (Settings → BL Launcher). If you
move the folder, update the paths in BF3's launch options as well.

## Lutris

Lutris starts the executable directly in the prefix, so there is no helper
script, no launch options and no `Open from Steam` setting to deal with.

1. Extract `bl-native.exe` somewhere Lutris can read, for example
   `~/Games/bl-launcher/bl-native.exe` (keep it under your home folder for
   Flatpak Lutris).
2. In Lutris, click **+** → **Add locally installed game**:
   - **Game info**: name it `BL Launcher`, **Runner: Wine**.
   - **Game options**: **Executable** `~/Games/bl-launcher/bl-native.exe`,
     **Arguments** empty, **Wine prefix**: Battlefield 3's prefix (open the
     BF3 entry's configuration to copy it), **Wine version**: the same runner
     that runs Battlefield 3.
3. Save and start the BL Launcher entry. The first sign-in installs WebView2
   into that prefix automatically.
4. In **Settings → Game instance**, pick the Battlefield 3 copy if it isn't
   selected already. EA App must be installed and signed in in that prefix;
   BL Launcher starts BF3 through EA App. Joining a server starts the game.

Keeping BL Launcher as its own Lutris entry leaves BF3's entry untouched as a
fallback. If you prefer BF3's existing entry to open the launcher, set that
entry's **Executable** to `bl-native.exe` while keeping its prefix and Wine
version. If a Lutris copy doesn't start through EA App, start BF3 once from
its own Lutris entry (or start EA App in the prefix) and sign in there first.

**Open from Steam** is only shown for a Steam instance; Lutris has no
equivalent setting.

## Plain Wine and the Python helper (fallback)

For plain Wine prefixes, or when you can't or don't want to use the Steam
launch option or a Lutris entry, `scripts/linux/proton.py` starts
`bl-native.exe` in Steam's BF3 prefix. It needs Python 3.9+ and
[Protontricks](https://github.com/Matoking/protontricks#installation):

```sh
python3 scripts/linux/proton.py --exe "/path/to/bl-native.exe"
```

With Flatpak Protontricks, allow access to your Steam library and the folder
containing `bl-native.exe`.

The same helper can also be used as a one-time Steam launch option (older
setup, still works):

```text
python3 "/path/to/bl-launcher/scripts/linux/proton.py" --steam-command %command%
```

Sign-in errors are saved to `%LOCALAPPDATA%\com.bl.launcher.native\login-error.txt`.

## Game folder and HUD fix

The game folder is found automatically for the selected instance. Otherwise
set **Settings → Battlefield 3 folder** to the folder containing `bf3.exe`
(under Wine this is usually a `Z:` path). Close BF3 before installing the HUD
fix, which requires `bf3.exe` 1.6.0.0. Leave the HUD switch enabled so it is
turned off on PunkBuster servers.

## Build on Linux

Install Rust and LLVM tools (`clang-cl`, `lld-link`, `llvm-lib`, `llvm-rc`),
then:

```sh
rustup target add x86_64-pc-windows-msvc
cargo install --locked cargo-xwin
cd native
XWIN_ARCH=x86_64 cargo xwin build --locked --release --target x86_64-pc-windows-msvc
```

The output is `native/target/x86_64-pc-windows-msvc/release/bl-native.exe`.
This build omits the optional private-server Steam tunnel.
