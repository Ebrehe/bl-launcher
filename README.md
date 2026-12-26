# BL Launcher

A desktop launcher for **Battlefield 3 (PC)** that replaces the Battlelog website.
Built for Windows; on Linux it runs the same Windows executable inside BF3's
Steam/Proton prefix (one Steam launch option) or a Lutris/Wine prefix — see the
[Linux guide](docs/linux.md).

The launcher talks to Battlelog over plain HTTP (the same requests Battlelog's own JavaScript makes) and draws its window natively with [egui](https://github.com/emilk/egui) on the CPU, so it uses about 25–40 MB of memory and no GPU. A WebView is only opened to sign in to EA.

![BL Launcher's server list](docs/screenshot.png)

## Features

- **Servers**
  - Battlelog's filters, favourites and history, ping, and joining: queues, passwords and joining friends.
  - Real player counts: some servers fake theirs, and those are marked with "!".
  - Server details: the map rotation (the current map and the next ones), round time, team tickets, and a live scoreboard with every player's score, K/D and ping, team by team.
  - Live data comes from [bflist.io](https://bflist.io), since Battlelog no longer has a scoreboard for BF3.
- **Venice Unleashed**: a tab in the server list with every [Venice Unleashed](https://veniceunleashed.net) community server bflist.io can see. Bots are counted apart from people, and Join opens Venice Unleashed directly.
- **Campaign**: one click in the top bar starts the campaign through the EA app, offline, without Battlelog or signing in.
- **Co-op**: quick match, your missions and difficulties, friends' best scores.
- **Friends**: online status, join a friend, friend requests.
- **Soldier**: overview, weapons and vehicles (with their own pages), awards, assignments, dog tags, loadout, unlocks, player search.
- **Private servers**:
  - Host a Venice Unleashed server for Steam friends without opening ports, through a Steam relay tunnel.
  - List it publicly, and add bots ([fun-bots](https://github.com/Joe91/fun-bots)).
- **Settings**:
  - HUD fix mod ([bf3-hudfix](https://github.com/Bartis1313/bf3-hudfix)), turned off automatically for PunkBuster servers (optional).
  - PunkBuster install and repair, EA license repair.
  - "Play" in Steam opens the launcher, on Windows and with Linux Steam.
  - Start the EA app (and Steam for the Steam copy) when the launcher opens.
  - Self-update.
- **Players online**: BF3 and Venice Unleashed player counts at the bottom right.
- **Controller**: Xbox-style controllers (XInput). The left stick moves the cursor, LB/RB switch sections, and Start joins the selected server.
- **Join problems** are handled the way Battlelog handles them, using the game's own error codes. A game crash while connecting is reported instead of the game silently closing.

## Download

Get `bl-native.exe` from the [latest release](https://github.com/Ebrehe/bl-launcher/releases/latest) and run it. It updates itself from this page (Settings → BL Launcher).

You need Battlefield 3 in the EA app (Steam or EA copy) and an EA account with a BF3 soldier.

On Linux, also get [`bl-launcher-steam.sh`](native/src/steam/bl-launcher-steam.sh)
for the Steam setup, then follow the [Steam/Lutris guide](docs/linux.md). No
Wine or Python commands are needed: paste one launch option for Steam, or add
`bl-native.exe` as a Lutris Wine game entry.

## Building

Rust (stable, MSVC) on Windows.

```powershell
cd tunnel; cargo build --release   # Steam tunnel, embedded into the launcher
cd ..\native; cargo build --release
```

The exe is `native\target\release\bl-native.exe`. `src-tauri` + `ui` is the older WebView-based launcher (Tauri 2).

## Notes

Not affiliated with EA, DICE or Valve. Battlefield and Battlelog are trademarks of Electronic Arts. The Steam tunnel currently uses Valve's test AppID 480.
