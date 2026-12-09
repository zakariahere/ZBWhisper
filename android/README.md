# ZBWhisper for Android

A floating bubble with the ZB mark. Hold it, talk, let go: the recording goes to
ZBWhisper on your PC, Cohere Transcribe 2 writes it there, and the text is typed into the
app you are in. Nothing runs on the phone but the microphone.

The phone reaches the PC over [Tailscale](https://tailscale.com), so it works away from home
and no port is opened on the router.

## Set up

1. **On the PC:** install Tailscale and sign in. In ZBWhisper, open **Settings → Phone** and
   turn on **Allow my phone**. Allow it through Windows Firewall if asked.
2. **On the phone:** install Tailscale from the Play Store, signed in to the same account.
3. **Build and install this app:** open the `android` folder in Android Studio, plug the
   phone in with USB debugging on, and press Run.
4. **In the app:** paste the address and key from the PC's Settings, then **Test connection**.
   Grant the permissions it lists, and **Start the bubble**.

### Typing into other apps

Typing goes through an accessibility service, **ZBWhisper typing**. Android greys out its
switch for apps that were not installed from the store. To allow it: **App info → ⋮ →
Allow restricted settings**, then turn it on under **Accessibility → Installed apps**.

Without it, the bubble still works: the text lands on the clipboard instead.

## How it works

| File | Role |
|---|---|
| `BubbleService.kt` | Foreground service (type `microphone`): the bubble, recording, the trip to the PC |
| `BubbleView.kt` | The bubble: ZB mark on graphite, a ring that shows the state and your voice level |
| `Recorder.kt` | 16 kHz mono 16-bit, the format the PC's model wants, wrapped as a WAV |
| `ZbClient.kt` | `POST /transcribe` and `GET /health` against `src-tauri/src/phone.rs` |
| `TextInserter.kt` | Accessibility service: puts the text at the cursor of the focused field |
| `MainActivity.kt` | Setup: address, key, permissions, start and stop |

No libraries: AGP 9.1 with built-in Kotlin, Gradle 9.3.1, minimum Android 10.
