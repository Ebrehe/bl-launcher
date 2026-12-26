# Linux / Steam / Proton / Lutris

Run BL Launcher inside a Wine prefix that has Battlefield 3 and the EA App
installed. For Steam, use BF3's Proton prefix (AppID `1238820`); for Lutris or
plain Wine, use the same prefix where your EA Play / Origin copy is installed.

## Requirements

- Battlefield 3 launched once, with EA App installed and an EA login that works.
- For Steam/Proton: Python 3.9+ and
  [Protontricks](https://github.com/Matoking/protontricks#installation).
- `bl-native.exe` from a release or built as shown below.

With Flatpak Protontricks, allow access to your Steam library and the folder
containing `bl-native.exe`.

## Launch

```sh
python3 scripts/linux/proton.py --exe "/path/to/bl-native.exe"
```

Click **Sign in**. The first sign-in automatically downloads and installs
WebView2 into BF3's prefix, with progress shown in the status line; no separate
setup script is needed. Sign-in errors are saved to
`%LOCALAPPDATA%\com.bl.launcher.native\login-error.txt`.

If Steam opens Battlelog without EA App, use these BF3 launch options:

```text
python3 "/path/to/bl-launcher/scripts/linux/proton.py" --steam-command %command%
```

## Play in Steam

Use this for the Steam copy. Start the launcher as above (not through Steam),
then enable **Settings → Open from Steam**. The launcher edits BF3's launch
options and restarts Steam. To undo it, disable the setting or remove the
`sh "…/bl-launcher-steam.sh" "…"` part from BF3's launch options.

## Lutris and other Wine prefixes

BL Launcher is a normal Windows executable, so it runs under Lutris's Wine
runner without a Linux helper. Add a Lutris game entry for BL Launcher (or run
it through the runner directly) with:

- **Wine prefix**: the prefix where Battlefield 3 and EA App are installed.
- **Wine version**: the same runner that runs Battlefield 3.
- **Executable**: `bl-native.exe`.

The first sign-in downloads and installs WebView2 into that prefix
automatically. EA App must be installed and signed in there; BL Launcher starts
BF3 through EA App. **Open from Steam** is only shown for a Steam instance.

Settings → **Game instance** lists every copy found in the registry, EA App
offers, Steam libraries and Lutris configs, and lets you switch between them.
Rescan after installing or moving a copy. The launcher accepts `--instance <id>`,
`--dir <folder>` and `--prefix <path>` for scripts.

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
