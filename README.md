# Twofold

Two-way folder mirroring for macOS. Pick two folders (say, two backup drives) and Twofold
keeps them identical: whatever you add, change, move or delete on one shows up on the other.

- Works when only one side is connected: changes are remembered and synced the next time both
  are there.
- Syncs as soon as both folders appear, then watches them and syncs again 30 seconds after
  the last change.
- Runs in the background and starts again at login. A notification tells you when a sync starts
  and when it's done.
- A conflict (the same file changed on both sides) is skipped and logged, never guessed at.

Under the hood it's [Unison](https://github.com/bcpierce00/unison), which ships inside the
app: nothing else to install.

## Install

```sh
brew install sethhorsley/tap/twofold
```

## Use

1. Open Twofold, click **+ Add pair**, give it a name and choose folder A and folder B.
2. Click **Save**, then **Turn on** (top right) to start background sync.

The first sync reads every file on both sides, which can take a while for big drives. Files
that exist on only one side are copied over. Files that differ on both are left alone and
listed in the log.

macOS may ask whether Twofold can access removable volumes. Allow it, or drives can't be read.

### Menu bar

While background sync is on, Twofold shows an icon in the menu bar: a checkmark when your
pairs are in sync, circling arrows while syncing, a warning triangle when something needs a
look, and ⇄ while it waits for folders to be connected. While a sync runs it shows the
percentage next to the icon, and the menu shows the phase (scanning, comparing, copying), how
much is done, the time left and the file being copied. The menu lists each pair's last sync
and has Sync Now, Open Twofold, Open Logs and Turn Off Background Sync. Hide the icon with the
**Menu bar icon** checkbox (or `menu_bar = false`).

### Command line

The cask also installs `twofold`:

```
twofold status   # each pair's last sync
twofold sync     # sync every connected pair now
```

## Config

`~/.config/twofold/config.toml`, written by the app. You can edit it by hand: the
background service reloads within a few seconds.

```toml
notify = true        # notification when a sync starts and finishes
debounce_secs = 30   # wait this long after the last change before syncing
menu_bar = true      # status icon in the menu bar

[[pair]]
name = "Backup drives"
a = "/Volumes/BK"
b = "/Volumes/BK1 - manual"
enabled = true
ignore = ["Path Library/Caches"]   # optional extra Unison ignore patterns
```

Always ignored: `.DS_Store`, `._*` and the per-volume macOS folders (`.Spotlight-V100`,
`.fseventsd`, `.Trashes`, …). Finder metadata and resource forks aren't synced (Unison's
`rsrc = false`), because macOS changes them on its own and they'd show up as conflicts.

## Files

| What | Where |
|---|---|
| Config | `~/.config/twofold/config.toml` |
| Logs (one per pair) | `~/Library/Logs/Twofold/` |
| Unison's sync state, status | `~/Library/Application Support/Twofold/` |
| Background service | `~/Library/LaunchAgents/com.sethhorsley.twofold.plist` |

## Build

```sh
./build-app.sh   # dist/Twofold.app and dist/Twofold-<version>.zip (universal)
```

Set `SIGN_ID` and `NOTARY_PROFILE` to sign with a Developer ID and notarize.

## License

MIT. The bundled Unison binary is unmodified and licensed under the GPL v3
(`Twofold.app/Contents/Resources/unison-LICENSE.txt`); its source is at
https://github.com/bcpierce00/unison.
