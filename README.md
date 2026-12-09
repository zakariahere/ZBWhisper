# ZBWhisper

Local voice dictation and meeting notes for Windows. Hold `Ctrl` + `Win` in any app, speak
English or French, let go: the text is typed where your cursor is. The speech model runs on
your own CPU and nothing leaves the PC.

![The dictation pill shown while you hold the shortcut](docs/screenshots/pill.png)

![ZBWhisper Dictation page](docs/screenshots/dictation.png)

Built with Tauri 2 (Rust core, React UI) on the `@zakaria/brand-kit` Systems in Motion identity.

## What it does

- **Dictation** in English and French. The language is detected automatically, and Cohere
  Transcribe 2 can leave out the fillers ("uh", repeats, false starts) as it writes.
- **Meetings**: records the microphone and what the speakers play, writes the transcript while
  people talk, and can turn it into notes with a language model running on your machine.
- **A personal dictionary** for the names and jargon the model mishears, learned from the fixes
  you make.
- **An opt-in training set**: keep your recordings next to their corrected text, ready for
  fine-tuning the speech model later.
- **Open models**, downloaded once and run offline.
- **Dictation from your phone** (Android): a floating bubble with the ZB mark. Hold it, talk,
  let go; the PC writes the text over [Tailscale](https://tailscale.com) and it is typed into
  the app you are in. See [Phone](#phone).

| Dictionary | Models |
|---|---|
| ![Dictionary page](docs/screenshots/dictionary.png) | ![Models page](docs/screenshots/models.png) |

![Meetings page](docs/screenshots/meetings.png)

## Status

Version 0.1.1. Dictation is used daily and tested with a real voice. The rest is built but
less proven:

- Meetings have not been run through a real call yet. Notes need a local language model.
- The first-generation Cohere Transcribe is selectable but untested inside the app.
- **Leave out fillers** was checked on three recordings, in English and French. It has not
  been tried on a meeting.
- The language-model clean-up pass for dictations is untested.
- The phone app works on one Samsung phone (Android 17), tried in WhatsApp. It is a debug
  build, installed with `adb`, and has no tests of its own yet.
- The installer is not code-signed.
- The Dictation screenshot and the pipeline figure were made when Parakeet was the default.

## Requirements

- Windows 11 (the UI uses the WebView2 runtime that ships with it).
- Rust with the MSVC toolchain, Node.js and pnpm.
- CMake, to compile the C++ library behind Cohere Transcribe 2 on the first build.
- **The brand kit.** `@zakaria/brand-kit` is linked from a sibling folder, `../cvnext/brand-kit`,
  and is not published. Without that folder the project does not build.

## Run

```powershell
pnpm app
```

That starts Vite and the native shell together. First launch: open **Models** and download
Cohere Transcribe 2 (1.4 GB, one time). Then hold `Ctrl` + `Win` in any app and talk.

| Command | What it does |
|---|---|
| `pnpm app` | Desktop app in development mode |
| `pnpm dev` | UI only, in a browser, against a fake core with sample data |
| `pnpm bundle` | Release build and NSIS installer (9 MB) under `src-tauri/target/release/bundle` |
| `pnpm typecheck` | TypeScript check |
| `cargo test` (in `src-tauri`) | Rust unit tests |

`pnpm dev` accepts `?phase=recording` or `?phase=transcribing` to preview those states, and
`/overlay.html` shows the dictation pill.

Only one copy of the app runs at a time. Quit the installed one from the tray before
starting `pnpm app`.

## How it works

![From key press to pasted text: keyboard hook, capture at 16 kHz, Parakeet on the CPU, dictionary rules and paste](docs/pipeline.png)

1. **Shortcut.** A low-level keyboard hook watches for the chord in every app.
2. **Capture.** The microphone is recorded and resampled to 16 kHz.
3. **Speech model.** Cohere Transcribe 2 runs on the CPU: a 5.4 second dictation takes about
   600 ms. Parakeet is the faster choice, at about 220 ms for the same clip.
4. **Output.** Dictionary rules are applied, the text goes to the clipboard, a synthetic
   `Ctrl`+`V` pastes it, and the previous clipboard content is put back.

### The shortcut

`Ctrl` + `Win` has no letter in it, and the standard Windows API for global shortcuts
(`RegisterHotKey`) cannot register a chord made only of modifiers. ZBWhisper installs a
`WH_KEYBOARD_LL` hook and tracks the chord itself:

- If another key joins within 800 ms, you meant a longer shortcut (`Ctrl`+`Win`+arrow, for
  example) and the recording is dropped.
- A mask key is sent so that releasing `Win` does not open the Start menu.
- Injected key events are ignored, so the app does not react to its own paste.

The shortcut and its mode (hold to talk, or press to toggle) are yours to change under
**Settings**. **Start with Windows** (Settings, installed app only) launches the app in the
tray at sign-in, with no window. It is one value under the current user's `Run` registry
key, which the uninstaller removes.

## Models

| Model | Size | Languages | Notes |
|---|---|---|---|
| [Cohere Transcribe 2](https://huggingface.co/CohereLabs/cohere-transcribe-2.0) (Apache-2.0) | 1.4 GB | 14 languages, detected automatically | Default. Lowest published error rate of the three. Slower than Parakeet. |
| [Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) (NVIDIA, CC-BY-4.0) | 670 MB | 25 European languages, detected automatically | The fast one: about 25× faster than real time on CPU. |
| [Cohere Transcribe](https://huggingface.co/CohereLabs/cohere-transcribe-03-2026) (Apache-2.0) | 2.0 GB | 14 languages, EN or FR chosen by you | First generation. Larger and slower. |

Parakeet and the first Cohere run through ONNX Runtime (`transcribe-rs`). Cohere Transcribe 2
is a 4-bit GGUF run by [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp)
(`transcribe-cpp`), whose C++ library is compiled on the first build and needs CMake. All
three run on the CPU. The GPU is not used, on purpose: the models are fast enough without it.

### Leave out fillers

Cohere Transcribe 2 can write a clean transcript by itself: no "uh" or "euh", no repeats, no
false starts. Turn it on under **Settings → Voice → Leave out fillers** (off by default). It
costs no extra time, and it applies to dictations and meetings. The other two models write
every word they hear, so the switch is disabled while one of them is selected.

![The Voice settings, with the Leave out fillers switch turned on](docs/screenshots/fillers.png)

| Switch off | Switch on |
|---|---|
| Well man, this sentence has been written through, uh, ZB Whisper. | Well man, this sentence has been written through ZB Whisper. |

This is not the same as **Clean up dictations**, which sends the text through a language
model afterwards and adds its thinking time.

### Checking a model

To check a model against real recordings (16 kHz mono 16-bit WAV), from `src-tauri`:

```powershell
$env:ZB_MODELS="$env:APPDATA\lu.zakaria.zbwhisper\models"; $env:ZB_WAVS='C:\path\a.wav;C:\path\b.wav'; cargo test smoke -- --ignored --nocapture
```

`ZB_MODEL` picks the model (default `cohere-transcribe-2`), `ZB_LANG` the language (default
`auto`), and `ZB_CLEAN=1` asks for the transcript without fillers.

## Dictionary and training set

The speech model mishears names and jargon ("Zakaria" came out as "the carrier"). The
**Dictionary** holds rules of the form *when it writes X, write Y*, applied to every
dictation and meeting transcript. A rule matches whole words, ignores case, and keeps a
sentence-opening capital.

The quick way to add a rule: under **History**, choose **Edit** on a dictation and fix it.
ZBWhisper compares the two versions word by word, shows the replacements you made, and
offers to remember each one. Rules are offered, never applied silently.

**Keep my recordings** (Dictionary page, off by default) also stores each dictation's audio
as a 16 kHz WAV next to a JSON file with the model's raw text, the corrected text, and
whether you fixed it by hand. Dictations made with **Leave out fillers** on are marked
`cleaned`, because their text no longer matches the audio word for word. **Export manifest**
writes `manifest.jsonl` in the layout NVIDIA NeMo fine-tunes from. Nothing is trained yet:
this only collects the data.

### Accuracy roadmap

| Step | State |
|---|---|
| 1. Keep recordings with their text (opt-in) | Built |
| 2. Learn dictionary rules from hand-made fixes | Built |
| 3. Bias the decoder toward dictionary words while it listens | Not started |
| 4. Fine-tune Parakeet on the collected set | Not started; needs hours of corrected audio |

Steps 3 and 4 were planned around Parakeet. With Cohere Transcribe 2 as the default they need
a second look before either is started.

Only clips corrected by hand count as training labels. Training a model on its own
uncorrected output would teach it its own mistakes.

## Meeting notes

Meetings record the microphone and, optionally, what the speakers play (WASAPI loopback).
The transcript is written while people talk. Notes need a language model served over an
OpenAI-compatible API on your machine; set it under **Settings → Language model**. With
Ollama, for example:

```powershell
ollama pull qwen3:8b
```

## Phone

The phone records; the PC does the rest. An Android app in [`android/`](android/README.md)
shows a floating bubble over every app:

- **Hold, talk, let go**: sent on release, like the desktop shortcut.
- **Tap once**: recording runs until the next tap, for long dictations.
- **Slide it right away**: moves the bubble; it snaps to the edge.

The recording goes to ZBWhisper on the PC, which runs it through the same model, language,
fillers setting and dictionary as a dictation made there. The text comes back and is typed
at the cursor of the app you are in. Phone dictations show up in the PC's history, marked
*From the phone*, where you can correct them like any other.

```
phone ──WAV──▶ Tailscale ──▶ PC :8765  POST /transcribe ──▶ Cohere Transcribe 2 ──▶ dictionary
  ▲                                                                                  │
  └──────────────────────────────── {"text": "…"} ◀──────────────────────────────────┘
```

**On the PC**, turn on **Settings → Phone → Allow my phone** (off by default). The section
shows the address and a key to copy into the phone app. The server answers only devices on
your Tailscale network (`100.64.0.0/10`) or the PC itself, and only requests that carry the
key. Windows Firewall asks once whether to let it through.

**Why Tailscale and not a public tunnel:** the two devices talk directly, encrypted end to
end, and the PC is never reachable from the internet. Personal use is free.

**On the phone**, the app needs the microphone, permission to draw over other apps, and an
accessibility service (**ZBWhisper typing**) to put the text into other apps' fields. Google
Play Protect blocks an app that asks for those when it is installed from a file, so install
it from the PC over USB:

```powershell
cd android; .\gradlew.bat assembleDebug; adb install -r app\build\outputs\apk\debug\app-debug.apk
```

Building needs the Android SDK (Android Studio's, or the command-line tools) and a JDK 17 or
newer; `adb` is in the SDK's `platform-tools` folder, and USB debugging must be on. Setup and the restricted-settings step for the accessibility service are in
[android/README.md](android/README.md).

## Good to know

- **Bluetooth microphones wake up slowly.** A headset can take over half a second before it
  sends any audio. Press, wait a beat, then speak, or a short dictation may come back as
  "Nothing heard". From `src-tauri`, this prints the level of every microphone over four seconds:

  ```powershell
  cargo test mic_probe -- --ignored --nocapture
  ```

- **Text typed twice** means a second dictation tool is listening on the same shortcut. Wispr
  Flow also uses `Ctrl` + `Win`: quit it, or change the shortcut in one of the two apps.
- **Data** lives in `%APPDATA%\lu.zakaria.zbwhisper` (settings, history, dictionary,
  meetings, models, dataset).
- **Closing the window** hides the app in the tray; the shortcut stays armed. Quit from the
  tray icon.

## Layout

```
src/                 React UI
  pages/             Dictation, Meetings, Dictionary, Models, Settings
  components/        SignalMeter (the five-path level meter), Markdown, controls
  overlay.tsx        The always-on-top dictation pill
  mock.ts            Fake core for the browser preview
src-tauri/src/
  audio.rs           Capture, loopback mixing, 16 kHz resampler
  engine.rs          The loaded speech model
  models.rs          Model catalog and downloader
  hotkey.rs          Global shortcut: chord matcher + low-level keyboard hook
  autostart.rs       Start with Windows (the Run registry key)
  dictation.rs       Hotkey → record → transcribe → paste
  dictionary.rs      Replacement rules, and learning them from a hand-made fix
  dataset.rs         Kept recordings with their text, and the NeMo manifest
  meetings.rs        Long recordings, transcribed as they arrive
  llm.rs             OpenAI-compatible client for notes and cleanup
  paste.rs           Clipboard and synthetic Ctrl+V
  phone.rs           The phone app's endpoint: Tailscale-only, key-checked, one request at a time
  store.rs           Settings, history and meetings as JSON
android/             The phone app (Kotlin, no libraries): bubble, recorder, text inserter
docs/                Screenshots and the pipeline figure used in this file
```

## Licence

Copyright (c) 2026 Zakaria Bouazza. The code is published under the
[PolyForm Strict License 1.0.0](LICENSE.md): you may read it and use it for personal and
other non-commercial purposes, but not change it, build on it, or redistribute it. This is
source-available, not open source. For anything else, ask.

The speech models and the libraries ZBWhisper uses keep their own licences (the models'
are listed in the table above).
