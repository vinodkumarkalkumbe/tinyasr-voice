# TinyASR Voice

Offline desktop voice dictation for **English**, **मराठी (Marathi)**, and **हिंदी (Hindi)** powered by [dkaraush/tinyasr](https://github.com/dkaraush/tinyasr).

Press a global shortcut from any app, speak naturally, and TinyASR Voice automatically detects the language (or uses your pinned language), transcribes locally with quantized INT4 Zipformer models, and pastes the text directly into the active control.

## Features

- **3 Languages + Auto-Detect**: Supports **English (`en`)**, **Marathi (`mr`)**, and **Hindi (`hi`)**, plus **Auto** mode powered by `tinylid` + Silero VAD.
- **Instant Language Switching**: Keeps both `en-ru-uk.tzf` (~32 MiB) and `hi-mr-ur.tzf` (~30 MiB) loaded in memory (~240 MB RAM total).
- **Live Streaming + Full-Context Second Pass**: Shows real-time preview while speaking, then runs a full-context beam search pass (`beam=4`) on stop for accurate punctuation and capitalization.
- **Global Shortcut Activation**: Configurable hotkey (default `Ctrl+Shift+Space`), plus single-instance IPC (`tinyasr-voice --toggle`) for Wayland (GNOME/KDE) keyboard shortcuts.
- **Direct Paste to Active Control**: Copies UTF-8 text (full Devanagari support) and simulates `Ctrl+V` (`Cmd+V` on macOS, `Ctrl+Shift+V` in Linux terminals). Optionally restores your previous clipboard and appends a trailing space.
- **Floating Dictation Pill**: Compact always-on-top indicator with live waveform bars, detected language badge, elapsed timer, and Stop/Cancel buttons.
- **Optional Paragraph Formatting (`tinypar`) & Context Biasing**: Automatically breaks long dictations into paragraphs and biases recognition toward custom names or terms.
- **100% Offline After Setup**: Downloads ~69 MB of models once on first launch (`en-ru-uk.tzf`, `hi-mr-ur.tzf`, `silero_vad.onnx`, `tinylid.bin`, `tinypar.tpar`).
- **System Tray Icon & History**: Runs quietly in the background with quick language switching and searchable recent dictations (Copy / Re-paste / Delete).

## Prerequisites (Linux / Ubuntu / Debian)

```bash
sudo apt-get install -y \
  libasound2-dev libwebkit2gtk-4.1-dev libgtk-3-dev \
  libayatana-appindicator3-dev libxtst-dev libxdo-dev \
  libxkbcommon-dev pkg-config libssl-dev \
  xdotool xclip
```

For Wayland pasting, install `wtype` (wlroots compositors) or `ydotool`.

## Prerequisites (Windows 10 / 11)

- **Git for Windows**: https://git-scm.com/download/win
- **Rust 1.85+ (MSVC toolchain)**: install via https://rustup.rs (accept installing **Visual Studio C++ Build Tools** when prompted)
- **WebView2 Runtime**: preinstalled on Windows 11 and modern Windows 10

## Build & Run

### Windows (PowerShell)

```powershell
cd tinyasr-voice
.\setup.ps1
.\target\release\tinyasr-voice.exe
```

### Linux / macOS

```bash
./setup.sh
./target/release/tinyasr-voice
```

Or manually (with `../tinyasr` sparse-cloned next to this directory):

```bash
cargo build --release
./target/release/tinyasr-voice
```

## CLI & Wayland Shortcut Commands

```bash
tinyasr-voice                                      # Launch desktop app
tinyasr-voice --hidden                             # Start minimized to system tray
tinyasr-voice --toggle                             # Start/stop listening (bind in GNOME/KDE)
tinyasr-voice --start | --stop | --cancel          # Control running instance
tinyasr-voice --lang auto|en|mr|hi                 # Switch active language
tinyasr-voice --show                               # Bring main window to front
tinyasr-voice --quit                               # Quit running instance
tinyasr-voice --download-models                    # Download models headlessly
tinyasr-voice --transcribe sample.wav --lang auto  # Transcribe a WAV file (JSON output)
```

## Keyboard Shortcut Setup

- **X11 / Windows / macOS**: Configure your shortcut directly in **Settings → Activation Shortcut** (presets: `Ctrl+Shift+Space`, `Alt+Space`, `Ctrl+Alt+V`, `Ctrl+Alt+Space`, `F9`, or custom).
- **Wayland (GNOME / KDE)**: Open **System Settings → Keyboard → Custom Shortcuts** and bind a shortcut to:
  ```
  /path/to/tinyasr-voice --toggle
  ```

## Model Storage

Models are stored locally in:
- **Linux**: `~/.local/share/tinyasr-voice/models/`
- **macOS**: `~/Library/Application Support/tinyasr-voice/models/`
- **Windows**: `%APPDATA%\tinyasr\tinyasr-voice\data\models\`

Override with `TINYASR_MODELS_DIR=/custom/path`.

Config and history are stored in `~/.config/tinyasr-voice/config.json` and `~/.local/share/tinyasr-voice/history.json`.

## License

Apache-2.0. Speech models and recognition engine by [dkaraush/tinyasr](https://github.com/dkaraush/tinyasr) (Apache-2.0) and Silero VAD (MIT).
