<p align="center">
  <img src="src-tauri/icons/128x128.png" alt="OpenDictate app icon" width="96">
</p>

<h1 align="center">OpenDictate</h1>

<p align="center"><strong>Free, open-source voice typing that runs on your own computer.</strong></p>

<p align="center">Press a shortcut, speak, and your words are typed into whatever app you're using.<br>Offline speech-to-text for Windows, macOS and Linux, with no account, cloud service or subscription required.<br>An open-source alternative to Wispr Flow and Superwhisper.</p>

<p align="center">
  <a href="https://github.com/Muhammad-Waleed381/OpenDictate/releases/latest"><img src="https://img.shields.io/github/v/release/Muhammad-Waleed381/OpenDictate?color=562ff7&label=release" alt="Latest release"></a>
  <a href="https://github.com/Muhammad-Waleed381/OpenDictate/releases"><img src="https://img.shields.io/github/downloads/Muhammad-Waleed381/OpenDictate/total?color=562ff7&label=downloads" alt="Downloads"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-562ff7" alt="Windows, macOS and Linux">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-562ff7" alt="MIT licence"></a>
  <a href="https://github.com/Muhammad-Waleed381/OpenDictate/stargazers"><img src="https://img.shields.io/github/stars/Muhammad-Waleed381/OpenDictate?style=social" alt="GitHub stars"></a>
</p>

<p align="center">
  <a href="https://github.com/Muhammad-Waleed381/OpenDictate/releases/latest"><strong>Download</strong></a> &nbsp;•&nbsp;
  <a href="https://opendictate.dev"><strong>Website</strong></a> &nbsp;•&nbsp;
  <a href="https://opendictate.dev/docs"><strong>User guide</strong></a> &nbsp;•&nbsp;
  <a href="#faq"><strong>FAQ</strong></a> &nbsp;•&nbsp;
  <a href="CONTRIBUTING.md"><strong>Contributing</strong></a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/home-recording-dark.png">
    <img src="docs/screenshots/home-recording.png" alt="OpenDictate recording: the window lit up On air, with a voice level meter and the words being spoken" width="820">
  </picture>
</p>

## Highlights

- **Types into any app.** Email, chat, documents, your code editor, the terminal, AI coding tools. One shortcut, everywhere.
- **Words appear as you speak.** Live models type each phrase while you talk. The others transcribe the moment you stop, in a fraction of the time you spoke.
- **Private by design.** Speech recognition runs on your computer. Your voice never leaves it, and there's no account or telemetry.
- **27 speech models plus 38 Telegram TinyASR packs.** NVIDIA Parakeet and Nemotron, OpenAI Whisper, Cohere Transcribe 2, Qwen3-ASR, Meta Omnilingual and more, from 30 MB to 1.9 GB. English by default, and over 1,600 languages across them.
- **AI polish built in.** Optional cleanup of filler words and rambling, a different style for each app, and editing selected text by voice, with a small model that also runs on your computer.
- **Made for heavy writers.** Voice commands, a personal dictionary, snippets, history with search, and stats.
- **Free and open source** under the MIT licence. No paid tier.

<p align="center"><sub>Not the <code>opendictate</code> package on the Snap Store, which is a separate app by another developer. This OpenDictate lives at <a href="https://opendictate.dev">opendictate.dev</a> and installs from the <a href="https://github.com/Muhammad-Waleed381/OpenDictate/releases/latest">releases page</a>.</sub></p>

---

## Download

Get the installer for your system from the [latest release](https://github.com/Muhammad-Waleed381/OpenDictate/releases/latest).

| Windows | macOS | Linux |
| :---: | :---: | :---: |
| `-setup.exe` (recommended) or `.msi` | Universal `.dmg` | `.AppImage`, `.deb` or `.rpm` |
| Windows 10 / 11, x64 | Apple Silicon and Intel | x86_64 |
| | | **NVIDIA GPU:** `_amd64-cuda.deb` |

The `-cuda` installer runs speech models on an NVIDIA GPU. It needs the NVIDIA driver, CUDA 12 and cuDNN 9, and falls back to the CPU without them. It is published from v0.4.2 onward, for Linux only: there is no Windows CUDA build until sherpa-onnx publishes one again. See [GPU acceleration](#gpu-acceleration).

On first launch, setup lets you pick a microphone, download a speech model (about 104 MB for the default) and see the default shortcut. You can change the shortcut in Settings. The app also downloads a live caption model (about 128 MB) in the background if it’s missing.

The installers are not code-signed yet, so Windows SmartScreen and macOS Gatekeeper may warn you the first time you open the app.

Once installed, OpenDictate tells you when a new version is out and can install it for you. See [Updates](#updates).

---

## How it compares

Cloud dictation tools send your audio over the internet and charge a monthly fee. OpenDictate runs current speech models **on your own hardware**: after a one-time model download, voice typing is fast, private and free.

How it compares with two popular alternatives, from their public sites, docs and source code in December 2026:

| | **OpenDictate** | **OpenWhispr** | **Superwhisper** |
| :--- | :--- | :--- | :--- |
| **Price** | Free | Free with local models; cloud plans from \$8 / month | Free with local Whisper; Pro \$8.49 / month, \$84.99 / year or \$249.99 once |
| **Source code** | Open (MIT) | Open (MIT) | Closed |
| **Account** | None | Only for its cloud features | Licence key for Pro |
| **Platforms** | Windows, macOS, Linux | Windows, macOS, Linux, iOS | macOS, Windows, Linux (Wayland only), iOS, Android |
| **Local speech models** | Parakeet, Whisper, Cohere Transcribe 2, Canary, SenseVoice, Qwen3-ASR, Moonshine, Omnilingual, Nemotron, TinyASR | Whisper, Parakeet, Nemotron, Cohere Transcribe 2 | Whisper; Parakeet and Cohere Transcribe 2 with Pro |
| **AI polish on your computer** | Yes, built in (Qwen3.5) | Yes, built in | Yes (S1-mini, English) |
| **A different style per app** | Yes (Modes) | Yes (tone per kind of app) | Yes (Modes, with Pro) |
| **Edit selected text by voice** | Yes | Yes | Yes (Super mode) |
| **Meeting recording** | No | Yes | Yes, with Pro |

OpenDictate does one job, dictation, in a small native app with no account and no cloud service behind it.

---

## Features

### Dictation
- **One shortcut everywhere.** <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Space</kbd> on Windows and Linux, <kbd>⌘</kbd>+<kbd>⇧</kbd>+<kbd>Space</kbd> on macOS. You can change it in Settings.
- **Toggle or hold-to-talk.** Press once to start and again to stop, or hold the keys while you speak. With hold-to-talk on, a quick tap starts a recording that runs until you press again. Hold-to-talk isn't available on GNOME, where shortcuts only report the key press.
- **Pause media while dictating** (optional). Music and videos pause while you record and resume afterwards: any player in your media controls on Linux and Windows, Music and Spotify on macOS.
- **Double-tap shortcuts on macOS.** Double-tap Fn, ⌘, ⌃, ⌥ or ⇧ to start dictating.
- **Hands-free mode.** Say a wake phrase ("hey dictate" or "computer" by default) to start. OpenDictate goes back to sleep after a period of silence that you choose, or when you say "go to sleep".
- **Words appear as you speak.** With a live (streaming) model, each phrase is typed while you say it. The last word or two wait until the model is sure of them, and a phrase that starts like a voice command is still handled whole. With other models, a small floating dock shows live captions while you speak.
- **Undo.** Take back the last insert with the Undo button, the tray menu, or by saying "scratch that".

### Voice commands
Commands work when you say them on their own. Ordinary sentences are typed as text. You can turn commands off in Settings.

| What you want | Say |
| :--- | :--- |
| Undo | "scratch that", "undo that" |
| Delete | "delete word", "delete line", "clear all" |
| New line / paragraph / tab | "new line", "new paragraph", "tab" |
| Bullet | "bullet point" |
| Change case | "all caps …", "camel case …", "snake case …", "title case …" |
| Browser tabs and scrolling | "new tab", "close tab", "next tab", "previous tab", "scroll down", "scroll up" |
| Send to a chat or AI tool | "send prompt …", "ask claude …" (or cursor, codex, chatgpt), "send", "submit" |
| Stop a running command | "interrupt", "stop process" |
| Open things | "search for …", "google for …", "open website …", "switch to Slack", "open app Figma" |
| Snippets | "insert snippet sig", "paste snippet standup" |

`git push`, `git pull` and other risky commands are only ever typed, never run. Say "send" to run them yourself. The full list is under **Settings → Voice commands → See all commands**.

### Words
- **Dictionary.** Add names, jargon and acronyms. Your spelling and capitalization are applied to every transcript, and streaming models that support it are also biased toward your terms. Import and export as a text file.
- **Snippets.** Save text you type often and insert it by voice. Templates can use `{date}`, `{time}`, `{datetime}` and `{clipboard}`. Import and export as JSON.
- **Spoken punctuation** (optional). Say "comma", "period", "question mark" or "exclamation point" and get the symbol.
- **AI voice polish** (optional). Clean up filler words ("um", "ah") and false starts, or turn rambling into bullet points, using the **built-in** model (Qwen3.5, downloaded from the Models tab and run on your computer by llama.cpp, no other software needed), a server on your own computer (Ollama, LM Studio, llama.cpp or anything OpenAI-compatible) or the Groq cloud. Set it up under **Settings → AI voice polish**.
- **Modes.** Polish each app's dictations in its own way: an email in Thunderbird or Gmail, a short message in Slack, Markdown in Obsidian, no changes in a code editor or terminal. Write your own instructions, let a mode see the text you copied (for a reply), or have it press Enter to send a chat message. Set them up under **Settings → Modes**. Modes need to know which app is in front: on GNOME with Wayland, install the [Window Calls](https://extensions.gnome.org/extension/4724/window-calls/) extension; on KDE with Wayland, install `kdotool`.
- **Edit selected text by voice** (optional). Select text, then say "make this more formal", "translate this to Spanish" or "turn this into bullet points". The rewrite replaces the selection. It uses the AI voice polish model and is not used in terminals, where the copy shortcut would stop the running program.
- **Cancel a dictation** with Esc, the × on the dock, the tray menu or `opendictate --cancel`. On most Wayland windows Esc does not reach the app, so bind a desktop shortcut to the command.
- **Your clipboard is kept.** Copied text is put back after a dictation is pasted, and dictations are marked so clipboard history can skip them (on Linux this needs Wayland and wl-clipboard 2.3 or newer). Images and files are not restored.

### History and activity
- **History.** Every dictation with its time, length and speed. Search all of it, edit an entry, copy or re-insert it, and export to JSON or CSV. When you fix a word in History, the app offers to add it to your Dictionary.
- **Keep recordings** (optional). Saves the audio of each dictation on your computer, so you can play it back or transcribe it again with another downloaded model and compare. About 2 MB per minute; deleting an entry deletes its recording. Recordings are not kept for live (streaming) models, continuous dictation or Handsfree.
- **Activity.** Words transcribed, number of dictations, day streak, best day, average speed compared with typing, and a year-long heatmap.

### Comfort and control
- **Dock visibility and position.** Show the dock always, only while dictating, or never. "Only while dictating" or "Never" is a good choice on OLED screens. Drag the grip to move the dock anywhere on screen, or pick a preset corner or edge in Settings; dragging from a preset switches it to Custom and remembers the spot.
- **Terminal mode.** Set the input target to "Shell (Bash, Zsh)" and editing commands use terminal-friendly keys. Undo is turned off there, because Ctrl+Z would suspend the running program.
- **Light, dark or system theme**, a collapsible sidebar (<kbd>Ctrl</kbd>/<kbd>⌘</kbd>+<kbd>B</kbd>), optional sounds, start with your computer, and a tray menu.
- **Private and offline.** Dictation works offline after the models download. You can turn off automatic update checks in **Settings → Updates**.

<p align="center">
  <img src="docs/screenshots/dock.png" alt="The floating dock showing a live caption" width="260">
</p>

---

## Screenshots

| Home | Dark mode |
| :---: | :---: |
| <img src="docs/screenshots/home.png" alt="Home right after a dictation was inserted, with Undo and how much quicker it was than typing" width="440"> | <img src="docs/screenshots/home-dark.png" alt="Home in dark mode" width="440"> |
| **Models** | **Settings** |
| <img src="docs/screenshots/models.png" alt="Models: the model in use, installed models and models to download, filtered by maker" width="440"> | <img src="docs/screenshots/settings.png" alt="Settings with a section bar and one row per setting" width="440"> |
| **History** | **Activity** |
| <img src="docs/screenshots/history.png" alt="History with search, export and per-entry actions" width="440"> | <img src="docs/screenshots/activity.png" alt="Activity: words, dictations, streak, best day, speed and a year-long heatmap" width="440"> |
| **Dictionary** | **Snippets** |
| <img src="docs/screenshots/dictionary.png" alt="Dictionary of names and jargon" width="440"> | <img src="docs/screenshots/snippets.png" alt="Snippets with placeholders" width="440"> |

---

## Speech models

[Telegram TinyASR](https://huggingface.co/TelegramMessenger/TinyASR) offers 38 CPU-only language packs. Choose **Telegram** in **Models**, select a pack, and download it once. Choose **Use** under **While you speak** for live typing or **After you stop** for full-recording transcription. Both use your dictionary. Parakeet remains the default.

**Settings → Language → Auto** uses TinyLID locally to choose among the languages in the selected pack. Live detection buffers about two seconds of audio before the first words appear. After a pause ends a phrase, Auto listens for the language again. Choose a writing system explicitly when a pack offers several for the same language. Pick a specific language for faster startup or short phrases. Each pack includes its own voice detector and language identifier. The [Rust runtime](https://github.com/dkaraush/tinyasr) and model weights are distributed under Apache 2.0.

The **Models** tab also offers 27 speech models from NVIDIA, OpenAI, Cohere, Alibaba, Meta and Useful Sensors. Most come from the [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) model releases; Cohere Transcribe 2 and Parakeet TDT 0.6B v3 run on [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp). They run on your CPU (the transcribe.cpp models can use the GPU; see [GPU acceleration](#gpu-acceleration)).

Speeds were measured on a 4-core laptop CPU (Intel Core i5-8350U, no GPU) with real speech, as time spent per second of audio. **0.1× means 10 seconds of speech takes about 1 second.** Newer CPUs are faster.

To time the default model on Linux, download it in **Models**, then run this from the repository root with a 16 kHz mono WAV file. Adjust the model path if you use a different data directory. The command prints the transcript and real-time factor (RTF) for two runs.

```bash
cargo run --release --locked -p opendictate-core --bin smoke -- file \
  "$HOME/.local/share/opendictate/models/parakeet-tdt-ctc-110m" nemo-ctc sample.wav
```

On x86, the transcribe.cpp models require AVX2, FMA, F16C and BMI2.

**Not sure which to pick?** Start with the default. For languages other than English, try Parakeet TDT 0.6B v3. To see words appear as you speak, use FastConformer 80ms.

### Transcribe after you stop speaking

| Model | From | Download | Languages | Speed | Notes |
| :--- | :--- | :---: | :--- | :---: | :--- |
| **Parakeet TDT 110M (int8)** | NVIDIA | ~104 MB | English | ~0.03× | **Default.** Fast and accurate on modest CPUs. |
| Parakeet TDT 110M Transducer (int8) | NVIDIA | ~108 MB | English | Not measured | |
| Parakeet TDT 0.6B v2 | NVIDIA | ~482 MB | English | Not measured | |
| Parakeet TDT 0.6B v3 | NVIDIA | ~485 MB | 25 European languages | ~0.05× | Higher accuracy, detects the language. Runs on transcribe.cpp. Older ONNX installs still work. |
| Parakeet TDT 0.6B Ultra | NVIDIA | ~487 MB | 25 European languages | Not measured | |
| Parakeet Unified En 0.6B | NVIDIA | ~501 MB | English | ~0.12× | Punctuation and casing built in. |
| Canary 180M Flash | NVIDIA | ~154 MB | English, German, Spanish, French | Not measured | |
| Moonshine Tiny | Useful Sensors | ~30 MB | English | Not measured | The smallest download. |
| Moonshine Base | Useful Sensors | ~111 MB | English | Not measured | |
| Whisper Tiny (en) | OpenAI | ~118 MB | English | Not measured | Smallest Whisper. |
| Whisper Base (en) | OpenAI | ~209 MB | English | ~0.15× | |
| Whisper Base | OpenAI | ~208 MB | 99 languages | Not measured | |
| Whisper Small (en) | OpenAI | ~636 MB | English | Not measured | |
| Whisper Small | OpenAI | ~639 MB | 99 languages | Not measured | |
| Whisper Distil Large v3.5 | OpenAI | ~529 MB | English | Not measured | |
| Whisper Turbo (Large v3) | OpenAI | ~564 MB | About 100 languages | ~0.6–0.8× | Large v3 accuracy. Slow without a GPU. |
| Whisper Medium (en) | OpenAI | ~1.9 GB | English | Not measured | |
| SenseVoice Small | Alibaba FunASR | ~163 MB | Chinese, English, Japanese, Korean, Cantonese | Not measured | |
| Qwen3-ASR 0.6B (int8) | Alibaba Qwen | ~879 MB | 30 languages | Not measured | |
| Omnilingual ASR 300M v2 | Meta | ~292 MB | 1600+ languages | Not measured | For languages other models don't cover. |
| Cohere Transcribe 2B (int8) | Cohere | ~1.7 GB | 14 languages | Not measured | Arabic, Chinese, Dutch, English, French, German, Greek, Italian, Japanese, Korean, Polish, Portuguese, Spanish, Vietnamese. |
| Cohere Transcribe 2 Nano | Cohere | ~335 MB | 14 languages | ~0.24× | The second generation, small. Detects the language by itself. |
| Cohere Transcribe 2 | Cohere | ~1.4 GB | 14 languages | Not measured | The second generation at full size. |

The language picker in Settings applies to the models that accept a chosen language: Whisper (except the English-only ones), Canary, SenseVoice, Qwen3-ASR, Cohere and Nemotron 3.5. The other models work out the language themselves or only support English.

### Transcribe while you speak

These live models type each phrase while you say it. Live typing is off while AI polish is on (polish needs the whole phrase), in copy-only mode, and with hold-to-talk on a shortcut that includes a modifier key.

| Model | From | Download | Languages | Speed | Notes |
| :--- | :--- | :---: | :--- | :---: | :--- |
| FastConformer 80ms | NVIDIA | ~99 MB | English | ~0.25× | Keeps up on modest CPUs. |
| Nemotron Speech Streaming EN 0.6B (160ms) | NVIDIA | ~464 MB | English | Not measured | |
| Nemotron 3.5 ASR Streaming 0.6B | NVIDIA | ~475 MB | 32 languages | Not measured | |
| Parakeet Unified 0.6B (Streaming) | NVIDIA | ~501 MB | English | ~4–5× | Too slow for live use on this laptop; needs a fast CPU or a GPU. The Models tab measures your machine and warns you. |

### AI polish models

For **Settings → AI voice polish → Built-in**. The first download also fetches llama.cpp's server (about 25 MB), which runs the model in a separate process on your computer.

| Model | From | Download | Notes |
| :--- | :--- | :---: | :--- |
| Qwen3.5 0.8B | Qwen | ~533 MB | **Default.** Quick on any recent CPU. |
| Qwen3.5 2B | Qwen | ~1.3 GB | Follows the instructions better; slower without a GPU. |

### Helper models

The app fetches the caption model on startup if it’s missing and Silero VAD with speech models. Settings offers the wake phrase model when you set up hands-free mode.

| Model | Download | Used for |
| :--- | :---: | :--- |
| Zipformer EN 20M | ~128 MB | Live captions in the dock (English). |
| Silero VAD v4 | ~0.6 MB | Detecting when you start and stop speaking. |
| Zipformer 3.3M (KWS) | ~18 MB | Wake phrases in hands-free mode. |

### GPU acceleration

The standard installers run models on the CPU, which is fast enough for the default model on any recent machine. The models run by transcribe.cpp (Cohere Transcribe 2, 2 Nano and Parakeet TDT 0.6B v3) are the exception: they can use the GPU in every installer, through Metal on macOS and Vulkan on Linux and Windows. Vulkan works with the usual graphics drivers from NVIDIA, AMD and Intel. On Linux and Windows, **Settings → GPU acceleration → Auto** (the default for new installs) uses a graphics card but not the graphics built into the processor, which were no faster than the CPU: on an Intel UHD 620 with an i5-8350U, Cohere Transcribe 2 Nano ran at the same speed on both, and Parakeet and Whisper Turbo ran slower on the GPU. To use built-in graphics anyway, pick **Vulkan**. The first load on a GPU takes longer (40 seconds on that laptop) while the driver compiles the shaders.

For the other models, the **CUDA installer** (`_amd64-cuda.deb`, Linux only for now) runs them on an NVIDIA GPU:

1. Install the NVIDIA driver, the CUDA 12 runtime and cuDNN 9.
2. Install the `-cuda` package from the [releases page](https://github.com/Muhammad-Waleed381/OpenDictate/releases). CUDA builds are published from v0.4.2 onward.
3. Leave **Settings → GPU acceleration** on **Auto**, or pick **CUDA**.

Check **Models → Runs on** to see which provider the loaded speech model uses. If the GPU can't be used, the app falls back to the CPU. Details are in [docs/GPU.md](docs/GPU.md).

---

## Platform notes

| | Windows | macOS | Linux |
| :--- | :--- | :--- | :--- |
| **Status** | Supported | Supported | Supported |
| **Typing into apps** | Clipboard + Ctrl+V | Clipboard + ⌘V | Clipboard + Ctrl+V (Ctrl+Shift+V in terminal mode) |
| **Start with system** | Registry `Run` key | LaunchAgent | XDG autostart entry |
| **Packages** | `.exe` (NSIS), `.msi` | Universal `.dmg` | `.AppImage`, `.deb`, `.rpm` |

**Linux**
- To send keystrokes, OpenDictate tries a virtual keyboard on `/dev/uinput` first, then `ydotool`, `wtype` and `xdotool`. At least one of them has to work on your system. See the [troubleshooting guide](https://opendictate.dev/docs#troubleshooting) for `/dev/uinput` access.
- It copies text with `wl-copy`, `xclip` or `xsel`, whichever is installed.
- On GNOME the shortcut is registered as a GNOME custom keyboard shortcut, and it toggles dictation.
- `switch to <app>` uses `wmctrl`, `xdotool`, `swaymsg` or `gtk-launch`.

**macOS**
- Allow microphone access when asked, and give OpenDictate Accessibility access (System Settings → Privacy & Security → Accessibility) so it can paste into other apps and use double-tap shortcuts.

**Windows**
- `switch to <app>` can only switch to apps that are already open. It doesn't launch them.
- An `.msi` install can't update itself. Use the `-setup.exe` installer if you want one-click updates.

---

## Updates

When a new version is out, OpenDictate shows a prompt. If your copy can update itself, **Update now** downloads the installer for your system, checks it against the SHA-256 checksum published with the GitHub release, installs it and restarts. On Linux `.deb` and `.rpm` installs you'll be asked for your password. The CUDA version always updates to the next CUDA version. If your copy can't update itself, the button opens the download page.

After setup, the app checks GitHub for updates when it opens and every 12 hours while it runs. You can turn that off under **Settings → Updates**.

---

## Privacy

OpenDictate is local-first:
- **Your audio stays on your computer.** Speech recognition runs on your CPU or GPU.
- **No telemetry.** No analytics, tracking or remote logging.
- **Local storage.** Dictionary words, snippets, and dictation history are kept in a local SQLite file in your user data directory. Recordings, when you choose to keep them, are WAV files in a `recordings` folder next to it.
- **AI voice polish is optional.** The built-in model runs locally. If you choose Groq or configure a remote OpenAI-compatible server, it receives the text you ask it to polish. Voice edits send the selected text and your spoken instruction as text.
- **Custom modes** can include the app name and window title with the instructions sent to the polish model. They include clipboard text only when you enable **Use copied text**.

---

## How it works

```
Microphone ──► Audio capture (PulseAudio / ALSA on Linux, cpal elsewhere)
                    │
     ┌──────────────┼───────────────────────────┐
     ▼              ▼                           ▼
Live captions   Speech detection            Wake phrase spotting
(Zipformer 20M) (Silero VAD, energy gate)   (hands-free mode)
                    │
                    ▼
            Speech recognition
  (Parakeet, Whisper, FastConformer, Omnilingual, Cohere)
  (sherpa-onnx, or transcribe.cpp for Cohere Transcribe 2
   and Parakeet TDT 0.6B v3)
                    │
                    ▼
     Voice commands, snippets, spoken punctuation,
          dictionary spelling, optional AI polish
          (built-in llama.cpp server, a local server or Groq)
                    │
                    ▼
       Clipboard + paste shortcut into the active app
 (uinput / ydotool / wtype / xdotool on Linux, enigo on Windows and macOS)
```

The app is a [Tauri 2](https://tauri.app) desktop app: a React and TypeScript interface (`src/`), a Rust backend (`src-tauri/`), and a Rust core for audio, models and text processing (`crates/opendictate-core/`) built on [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) and [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp). The built-in AI polish runs llama.cpp's `llama-server` as a helper process: llama.cpp and transcribe.cpp each bundle their own copy of ggml, so they cannot share one program.

---

## Building from source

### Prerequisites
- **Node.js** and npm (CI uses Node 24)
- **Rust** stable
- **CMake** and a C++ compiler, for the native sherpa-onnx and transcribe.cpp bindings

On Ubuntu or Debian, also install:

```bash
sudo apt update
sudo apt install -y libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf \
  libasound2-dev libpulse-dev libudev-dev libgtk-3-dev pkg-config cmake build-essential
```

### Run and build

```bash
git clone https://github.com/Muhammad-Waleed381/OpenDictate.git
cd OpenDictate
npm ci

npm run tauri dev     # run the app in development mode
npm test              # frontend tests (Vitest)
cargo test --workspace  # Rust tests
npm run tauri build   # build installers for your platform
```

Release installers for all three platforms are built by GitHub Actions when a `v*` tag is pushed.

To refresh the screenshots, run `npm run build`, start `npm run preview -- --port 4173 --strictPort`, then run `node scripts/take-screenshots.mjs` in a second terminal. The script uses a mock backend and a snapshot of the model catalog. Set `CHROMIUM_PATH` if your Chromium executable is somewhere other than `/snap/bin/chromium`.

---

## FAQ

**Does OpenDictate work offline?**
Yes. Once the models are installed, dictation and built-in AI polish work offline. The app fetches missing caption files at startup and periodically checks GitHub for [updates](#updates) unless you disable those checks. Groq and remote polish servers need a connection.

**Is it really free?**
Yes. It's MIT-licensed, with no paid tier, no account and no usage limits.

**Which languages does it support?**
It depends on the model. The default is English. Parakeet TDT 0.6B v3 covers 25 European languages, Whisper about 100, Qwen3-ASR 30, Nemotron 3.5 32, Cohere Transcribe 2 14, and Omnilingual ASR more than 1,600. See [Speech models](#speech-models).

**Do I need a GPU?**
No. The default model transcribes 10 seconds of speech in well under a second on a 2017 laptop CPU. A GPU helps the larger models; see [GPU acceleration](#gpu-acceleration).

**Does it work on Wayland?**
Yes. It types through a virtual keyboard (`/dev/uinput`), `ydotool` or `wtype`, and copies with `wl-copy`. On GNOME, hold-to-talk isn't available, and Modes need the Window Calls extension; see [Platform notes](#platform-notes).

**Can I dictate into the terminal or an AI coding tool?**
Yes. Set the input target to "Shell (Bash, Zsh)" for terminal-friendly keys, and use "send prompt …" or "ask claude …" to dictate a prompt and send it.

**How is it different from Wispr Flow or Superwhisper?**
OpenDictate is open source, runs every speech model on your own computer, needs no account, and is free on Windows, macOS and Linux. See [How it compares](#how-it-compares).

---

## Support the project

If OpenDictate saves you typing, a star helps other people find it. Bug reports, model requests and pull requests are welcome too.

<p align="center">
  <a href="https://star-history.com/#Muhammad-Waleed381/OpenDictate&Date">
    <img src="https://api.star-history.com/svg?repos=Muhammad-Waleed381/OpenDictate&type=Date" alt="Star history of OpenDictate" width="600">
  </a>
</p>

---

## Contributing

Bug fixes, new models, voice commands and UI work are all welcome. Read the [contributing guide](CONTRIBUTING.md) to get started.

---

## License

[MIT](LICENSE) © Muhammad Waleed.

Model names belong to their respective owners (NVIDIA, OpenAI, Meta, Cohere, Qwen, Silero, Next-gen Kaldi). Each model is distributed under its own license.

> *All product names, logos, and brands mentioned (such as Wispr Flow, Superwhisper, Apple Dictation, Windows Speech Recognition) are property of their respective owners. All company, product, and service names used in this document are for identification and comparative purposes only. Use of these names does not imply any endorsement or affiliation.*
