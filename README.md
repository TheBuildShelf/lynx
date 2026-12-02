# Marten

Lightweight, feature-packed screen recorder for Windows. Record **any window, game or monitor**.

- **Sources:** whole monitor, or any app/game window (Windows Graphics Capture, GPU-side, very low overhead)
- **Audio:** game/system sound, **only one app's sound** (per-app capture), microphone, with volume sliders, all mixed in sync
- **Instant replay:** always-on rolling buffer (15s – 5min); press a hotkey to save what just happened
- **Hotkeys that work in-game:** record/stop (F9), save replay (F10), screenshot (F11); all rebindable
- **Auto-capture:** list your games and Marten starts capturing the moment they launch
- **Library:** browse clips, fast **trim** (no re-encode), **vertical 9:16** export, shrink to **10 / 25 / 50 MB** for Discord, delete
- **Encoders:** NVIDIA NVENC, AMD AMF, Intel QuickSync, or CPU; H.264 or HEVC; MP4 or MKV
- **Tray:** lives in the system tray, optional start-hidden, optional storage cap that deletes oldest clips
- **Auto-updates:** checks GitHub releases, downloads new versions in the background, one click to install
- Recording is never lost if the game closes mid-capture; Marten saves what it has

## Build
    cargo build --release        # target/release/marten.exe
Or double-click `build-installer.bat` (installs Rust + Inno Setup via winget if needed, bundles FFmpeg) → `installer\Marten-Setup.exe`.
Pushing to GitHub also builds the installer via Actions; tag `vX.Y.Z` to publish a release.

## How it works
One FFmpeg process captures (`gfxcapture`) and hardware-encodes into 1-second segments in a temp folder. Replay/record just stitch segments with `-c copy`, so saving is instant and idle cost is one encoder. Needs a recent FFmpeg (8.0+); the installer bundles one, or use Settings → Download FFmpeg.

Config: `%APPDATA%\Marten\config.json`. Temp buffer: `%LOCALAPPDATA%\Marten\buffer`.
