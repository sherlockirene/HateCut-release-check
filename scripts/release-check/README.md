# Isolated HateCut release check

This repository is a **throwaway distribution channel**, not the HateCut source preview or stable download location. The two normal numeric GitHub releases (0.1.1701 and 0.1.1702) exist so the real updater can see them; it intentionally does not see GitHub prereleases. Their assets are not for daily use. They use ad-hoc macOS signing, not Developer ID or notarization.

The owner-only workflow first builds both versions for both CPU architectures with no secrets. A separate protected job signs updates with a key unique to this repository. We publish A and check real app startup, discovery (no newer version) and anonymous Silero VAD download on both runners before publishing B. Then the real A app must verify, install and restart into B, with the same disposable project state. Build products and model catalogue signatures alone do not count as an acceptance pass.

The app downloads Silero VAD from [faster-whisper v1.2.1](https://github.com/SYSTRAN/faster-whisper/tree/v1.2.1/faster_whisper/assets), verifies its signed architecture-specific catalogue and SHA-256, and checks 1,245,151 real bytes. This does **not** activate a speech runtime or test transcription, alignment, or punctuation. The [Silero](https://github.com/snakers4/silero-vad/blob/v6.0/LICENSE) and [faster-whisper](https://github.com/SYSTRAN/faster-whisper/blob/v1.2.1/LICENSE) MIT notices accompany these catalogues; model files are not mirrored here.

Here the app ID, verification key and release endpoints are different from the regular app's. CI uses fresh runners and disposable installation directories, never a user's app or a real project. See the independent **Isolated macOS release check** run for actual results.
