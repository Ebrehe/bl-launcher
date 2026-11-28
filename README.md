# BL Launcher

A desktop launcher for **Battlefield 3 (PC)** that replaces the Battlelog website.
Built for Windows; Linux users can run the Windows executable through BF3's
Steam/Proton prefix using the [Linux guide](docs/linux.md).

The launcher talks to Battlelog over plain HTTP (the same requests Battlelog's own JavaScript makes) and draws its window natively with [egui](https://github.com/emilk/egui) on the CPU, so it uses about 25–40 MB of memory and no GPU. A WebView is only opened to sign in to EA.

## Features

- **Servers**: Battlelog's filters, favourites and history, real player counts (some servers fake theirs), ping, map rotation and player list, joining (queue, passwords, joining friends).
- **Friends**: online status, join a friend, friend requests.
- **Soldier**: overview, weapons and vehicles (with their own pages), awards, assignments, dog tags, loadout, unlocks, player search.
- **Co-op and campaign**.
- **Private servers**: host a [Venice Unleashed](https://veniceunleashed.net) server for Steam friends without opening ports (Steam relay tunnel), list it publicly, add bots ([fun-bots](https://github.com/Joe91/fun-bots)).
- **Settings**: HUD fix mod ([bf3-hudfix](https://github.com/Bartis1313/bf3-hudfix)), PunkBuster install / repair, EA license repair, "Play" in Steam opens the launcher, self-update.
- Join problems are handled the way Battlelog handles them (its own error codes from the game), and a game crash while connecting is reported instead of silently closing.

## Download

Get `bl-native.exe` from the [latest release](https://github.com/Ebrehe/bl-launcher/releases/latest) and run it. It updates itself from this page (Settings → BL Launcher).

You need Battlefield 3 in the EA app (Steam or EA copy) and an EA account with a BF3 soldier.

On Linux, start with the [Proton setup, WebView2 login and troubleshooting guide](docs/linux.md).

## Building

Rust (stable, MSVC) on Windows.

```powershell
cd tunnel; cargo build --release   # Steam tunnel, embedded into the launcher
cd ..\native; cargo build --release
```

The exe is `native\target\release\bl-native.exe`. `src-tauri` + `ui` is the older WebView-based launcher (Tauri 2).

## Notes

Not affiliated with EA, DICE or Valve. Battlefield and Battlelog are trademarks of Electronic Arts. The Steam tunnel currently uses Valve's test AppID 480.
