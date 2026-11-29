# mini-sub-tran

Cross-platform desktop AI subtitle extraction, proofreading, translation, styling, and video export tool built with a pure Rust core (`mini-sub-core`), Tauri 2, Vue 3, and Tailwind CSS.

## Architecture

- **`crates/core` (`mini-sub-core`)**: Zero-GUI Rust core (`cargo tree -p mini-sub-core` contains no `tauri` dependency):
  - **Media Engine**: `FFmpeg` / `ffprobe` audio track probing, `16 kHz` mono PCM WAV extraction, exact frame capture, ASS subtitle preview rendering, soft-sub (`MKV` / `MP4`) and hard-sub (`MP4`) export with H.264 hardware encoder detection (`VideoToolbox`, `NVENC`, `QSV`, `AMF`, `VAAPI`, with `libx264` fallback).
  - **Dual-Track ASR**: Local `whisper.cpp` (`whisper-cli` supporting Apple Metal, Vulkan GPU, and CPU-only fallback) and OpenAI-compatible Cloud ASR.
  - **Linear Prompt-Cache LLM Pipeline**: OpenAI Chat Completions compatible client with deterministic smart sentence splitting, source proofreading, single-pass and two-pass reflection translation, step-level content-addressed caching (`rerun_from_step`), and token/cost estimation (`USD` / `CNY`).
  - **Subtitle & Quality Engine**: `SRT` / `ASS` parsing & generation, 4 built-in subtitle style presets (`SubtitleStyleTemplate`), and deterministic multi-language subtitle quality checks (`evaluate_subtitle_quality`).
  - **Storage & Resumable Downloader**: `rusqlite` SQLite persistence, credential abstraction (`FileSecretStore` / `InMemorySecretStore`), and HTTP `Range` resumable asset downloader with SHA-256 verification.
- **`src-tauri` (`mini-sub-tran-app`)**: Thin Tauri 2 desktop shell with `tauri-specta` generated TypeScript bindings (`src/bindings.ts`), system tray support, native file drop, and scoped `$APPCACHE/tasks/*/previews/**` asset protocol access.
- **`src/`**: Vue 3 + TypeScript + Pinia frontend featuring virtualized subtitle proofreading (`@tanstack/vue-virtual` for 10,000+ cues), real-time ASS frame preview, 4 UI locales (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`), light/dark/system themes with customizable accent color, and 8 built-in target languages (`zh-CN`, `zh-TW`, `en`, `ja`, `ko`, `fr`, `de`, `es`) plus custom language support.

## Lightweight Distribution & China Network Support

Desktop installers stay **<= 25 MB** (enforced by `scripts/check-bundle-size.mjs`) because external `FFmpeg` / `ffprobe` and `whisper-cli` binaries are **not** embedded in `src-tauri` (`externalBin` is omitted). On Linux, release workflows ship `.deb` packages (`<= 25 MB` lightweight target; building `.AppImage` locally bundles WebKitGTK/GTK/ICU at ~80+ MB). You can either:

1. Point `mini-sub-tran` to existing local `ffmpeg`, `ffprobe`, `whisper-cli`, and Whisper `.bin` model files via **Models & Engines → Import Local File**, or
2. Download prebuilt external assets from self-hosted GitHub Releases (`assets-v*` from `release-assets.yml`) or Hugging Face Whisper models with SHA-256 verification and HTTP `Range` resume.
   - Note: Self-hosted `assets-v*` `.tar.gz` / `.zip` archives package standalone `ffmpeg`/`ffprobe` or `whisper-cli` binaries. Until in-app archive auto-extraction is wired in a follow-up, unpack downloaded `.tar.gz`/`.zip` archives manually and register the extracted binary files via **Models & Engines → Import Local File** (Whisper `.bin` models can be imported directly without unpacking).

For users in mainland China or behind corporate firewalls, **Models & Engines** supports:
- **GitHub Mirror Prefix** (`github_mirror_prefix`) for GitHub Release binary archives.
- **Hugging Face Mirror Base** (`hf_mirror_base`, e.g., `https://hf-mirror.com`) for Whisper GGML models.
- **HTTP/SOCKS5 Proxy** (`proxy_url`) applied across asset downloads and LLM/ASR requests.

## macOS Gatekeeper & Downloaded Binary Permissions

Community `.dmg` releases and standalone `ffmpeg` / `ffprobe` / `whisper-cli` binaries are distributed without Apple Developer notarization.

If macOS Gatekeeper reports `"mini-sub-tran.app" is damaged and can't be opened` or blocks execution from an unidentified developer, move `mini-sub-tran.app` to `/Applications` and clear the quarantine attribute:

```sh
xattr -cr /Applications/mini-sub-tran.app
```

If you manually extract `ffmpeg`, `ffprobe`, or `whisper-cli` archives on macOS or Linux, ensure executable permissions (and clear macOS quarantine if downloaded via a browser):

```sh
chmod +x /path/to/ffmpeg /path/to/ffprobe /path/to/whisper-cli
# macOS only:
xattr -cr /path/to/ffmpeg /path/to/ffprobe /path/to/whisper-cli
```

## Local Development & Offline Verification

### Prerequisites

- **Rust**: stable toolchain with `rustfmt` and `clippy`
- **Node.js & pnpm**: Node.js `22+` and `pnpm` `10+`
- **FFmpeg & ffprobe**: available on `PATH` and built with `libx264` and `libass` (`ass` filter)
- **Linux system packages (Ubuntu 22.04 / 24.04)**:
  ```sh
  sudo apt-get update && sudo apt-get install -y --no-install-recommends \
    libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
    patchelf libssl-dev build-essential fonts-noto-cjk ffmpeg
  ```

### Commands

```sh
# Install JS dependencies and Playwright Chromium
pnpm install --frozen-lockfile
pnpm exec playwright install chromium   # on Linux, pass --with-deps

# Start browser-mock Vite dev server (uses VITE_MOCK_TAURI=1 / browser mock fallback)
pnpm dev

# Or launch the full Tauri desktop app (requires Rust + FFmpeg)
pnpm tauri dev

# Build frontend bundle
pnpm build
```

Run the full offline verification gate suite (`G1`–`G4`, matching `.github/workflows/ci.yml`):

- **Windows (PowerShell)**:
  ```powershell
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify.ps1 -Phase all
  ```
- **macOS / Linux (Bash)**:
  ```sh
  ./scripts/verify.sh all
  ```

Gate helper scripts can also be invoked directly:

```sh
node scripts/verify-manifest.mjs assets/manifest.example.json
node scripts/check-bundle-size.mjs <bundle_dir> --max-mb 25
```

## Real-LLM End-to-End Verification (L5, Opt-In)

Offline CI verification uses `MockHttpServer`, `fake-whisper`, and `VITE_MOCK_TAURI=1`. To run an opt-in live test against a real OpenAI-compatible LLM endpoint and local `FFmpeg`:

1. Copy `.env.live.example` to `.env.live.local` (gitignored) and fill in `LIVE_LLM_BASE_URL`, `LIVE_LLM_API_KEY`, and `LIVE_LLM_MODEL` (plus optional pricing/ASR variables).
2. Run the live suite:
   - **Windows**: `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/run-live-e2e.ps1`
   - **macOS / Linux**: `./scripts/run-live-e2e.sh`
   - Or directly via Cargo: `cargo test -p mini-sub-core --test live_e2e -- --ignored --nocapture`

## CI/CD Workflows

- [`.github/workflows/ci.yml`](.github/workflows/ci.yml): Runs `./scripts/verify.sh all` / `scripts/verify.ps1 -Phase all` across `ubuntu-24.04` (with `fonts-noto-cjk`), `macos-15`, and `windows-latest` on pushes/PRs to `main`.
- [`.github/workflows/release-assets.yml`](.github/workflows/release-assets.yml): Builds cross-platform `whisper-cli` (Metal / Vulkan / CPU with `-DGGML_OPENMP=OFF` and zero-Vulkan CPU dependency verification), natively verifies `darwin-x64` on `macos-15-intel`, packages static GPLv2+ `FFmpeg` (`libx264` + `libass`) with resolved FFmpeg versions and upstream source URLs, validates `manifest.json` via `verify-manifest.mjs --check-files`, and attaches `LICENSES/GPL-2.0.txt`, `LICENSES/THIRD_PARTY_LICENSES.md`, and `.github/workflows/release-assets.yml`.
- [`.github/workflows/release-app.yml`](.github/workflows/release-app.yml): Runs the 3-OS `ci.yml` verification gates first, builds Tauri 2 installers (`windows-x64`, `macos-arm64`, `macos-x64`, and `linux-x64` `.deb` on `ubuntu-22.04` for `glibc 2.35` compatibility), enforces the `<= 25 MB` `G4-3` size gate and zero-bundled-binary checks, and attaches `LICENSES/GPL-2.0.txt` + `LICENSES/THIRD_PARTY_LICENSES.md` when publishing `v*` tag releases.

## Licensing

- External static `FFmpeg` distributions enable `libx264` / GPL components under **GPL-2.0-or-later**. See [LICENSES/GPL-2.0.txt](LICENSES/GPL-2.0.txt) and [LICENSES/THIRD_PARTY_LICENSES.md](LICENSES/THIRD_PARTY_LICENSES.md) for license texts, configure flags, and corresponding source information.
- `whisper.cpp` / GGML and desktop/frontend dependencies are licensed under permissive terms (`MIT`, `Apache-2.0`, `ISC`, etc.); see [LICENSES/THIRD_PARTY_LICENSES.md](LICENSES/THIRD_PARTY_LICENSES.md).
