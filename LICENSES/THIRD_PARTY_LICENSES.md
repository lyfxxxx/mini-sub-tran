# Third-Party Licenses and Open-Source Compliance

`mini-sub-tran` does **not** bundle external heavy media or speech-inference binaries inside the desktop application installer (`src-tauri`). External `FFmpeg` / `ffprobe` and `whisper.cpp` (`whisper-cli`) executables are invoked out-of-process as standalone CLI tools and may be supplied locally by the user or downloaded on demand from self-hosted GitHub Releases.

When distributing prebuilt external asset archives through GitHub Releases, the licensing terms, upstream source references, and build recipes below apply.

---

## 1. FFmpeg & `ffprobe` (Static GPLv2+ Builds with `libx264` and `libass`)

- **License:** GNU General Public License Version 2 or later (`GPL-2.0-or-later`)
- **Full License Text:** [LICENSES/GPL-2.0.txt](./GPL-2.0.txt)
- **Upstream Project:** <https://ffmpeg.org/>
- **Upstream Source Archives:** <https://ffmpeg.org/releases/> and <https://git.ffmpeg.org/ffmpeg.git>

Because the distributed FFmpeg builds enable `libx264` and GPL components (`--enable-gpl`), the combined FFmpeg binary package is redistributed under the terms of **GPL-2.0-or-later**.

### Included Key Libraries & Licenses

| Component | Purpose in `mini-sub-tran` | License | Upstream Source |
| :--- | :--- | :--- | :--- |
| **FFmpeg / libav\*** | Audio extraction, frame capture, soft/hard muxing | `GPL-2.0-or-later` (with `--enable-gpl`) | <https://ffmpeg.org/releases/> |
| **x264 (`libx264`)** | Software H.264 video encoding fallback | `GPL-2.0-or-later` | <https://code.videolan.org/videolan/x264> |
| **libass** | ASS subtitle rendering (`ass` video filter) | `ISC` | <https://github.com/libass/libass> |
| **FreeType** | Font rasterization for `libass` | `FTL` / `GPL-2.0-or-later` | <https://freetype.org/> |
| **Fontconfig** | Font discovery / matching for `libass` | `MIT-style` | <https://www.freedesktop.org/wiki/Software/fontconfig/> |
| **FriBidi** | Bidirectional text layout (RTL/LTR) | `LGPL-2.1-or-later` | <https://github.com/fribidi/fribidi> |
| **HarfBuzz** | Complex text shaping (CJK & scripts) | `Old MIT` | <https://github.com/harfbuzz/harfbuzz> |
| **zlib** | Stream/container compression | `Zlib` | <https://zlib.net/> |
| **libiconv** | Character encoding conversion | `LGPL-2.1-or-later` | <https://www.gnu.org/software/libiconv/> |

### Build Recipe & Configure Flags

External static FFmpeg builds used with `mini-sub-tran` require GPLv2+ `libx264` support and `libass` subtitle filtering (`ass` filter). Representative configure flags for reproducing the GPLv2+ build from upstream FFmpeg + dependency sources:

```sh
./configure \
  --prefix=/opt/ffmpeg-static \
  --enable-gpl \
  --enable-static \
  --disable-shared \
  --disable-debug \
  --disable-doc \
  --enable-libx264 \
  --enable-libass \
  --enable-libfreetype \
  --enable-libfribidi \
  --enable-libharfbuzz \
  --enable-fontconfig \
  --enable-iconv \
  --enable-zlib
```

Verification checks run by CI before packaging:
- `ffmpeg -filters` includes the `ass` filter (`libass`).
- `ffmpeg -encoders` includes `libx264`.

### Corresponding Source Code & Written Offer (GPLv2 Section 3)

In compliance with Section 3 of the GNU General Public License Version 2:
1. Every GitHub Release distributing prebuilt `ffmpeg`/`ffprobe` binaries attaches `LICENSES/GPL-2.0.txt`, `LICENSES/THIRD_PARTY_LICENSES.md`, the build workflow/scripts (`.github/workflows/release-assets.yml`), and exact upstream source archive links / corresponding source bundles for the exact revisions packaged in that release.
2. **Written Offer (GPLv2 Section 3(b)):** For any release where a prebuilt GPLv2+ FFmpeg binary is distributed without an inline source tarball in the same download bundle, the maintainers offer to provide any third party, for at least three (3) years from the date of binary distribution, a complete machine-readable copy of the corresponding source code (including build scripts) at no charge beyond the actual cost of physically performing source distribution, or via direct download from the corresponding release source archive on GitHub Releases. Contact the project maintainers via the repository issue tracker or release contact metadata to request the archive.

---

## 2. `whisper.cpp` (`whisper-cli`) & GGML

- **License:** `MIT`
- **Copyright:** Copyright (c) 2023-2025 The ggml authors / Georgi Gerganov
- **Upstream Repository:** <https://github.com/ggml-org/whisper.cpp> (legacy mirror: <https://github.com/ggerganov/whisper.cpp>)
- **Whisper Model Weights (GGML format):** Derived from OpenAI Whisper (<https://github.com/openai/whisper>), licensed under `MIT`.

### Build Variants Distributed by Asset Releases

- `darwin-arm64-metal`: `whisper-cli` compiled with Apple Metal acceleration (`-DGGML_METAL=ON`).
- `darwin-x64-cpu`: `whisper-cli` compiled for Intel macOS CPU (`-DGGML_METAL=OFF`).
- `windows-x64-vulkan` / `linux-x64-vulkan`: `whisper-cli` compiled with Vulkan GPU acceleration (`-DGGML_VULKAN=ON`).
- `windows-x64-cpu` / `linux-x64-cpu`: Pure CPU `whisper-cli` compiled with `-DGGML_VULKAN=OFF` and verified free of `vulkan-1.dll` / `libvulkan.so.1` dynamic dependencies.

### MIT License Text (`whisper.cpp` / GGML)

```text
MIT License

Copyright (c) 2023-2025 The ggml authors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## 3. Core Desktop & Frontend Open-Source Components

`mini-sub-tran` is built on open-source libraries under permissive licenses (MIT / Apache-2.0 / ISC / Public Domain):

| Component | Category | License | Upstream |
| :--- | :--- | :--- | :--- |
| **Tauri 2** (`tauri`, `tauri-specta`) | Desktop Shell & IPC | `MIT` OR `Apache-2.0` | <https://github.com/tauri-apps/tauri> |
| **Vue 3** & **Pinia** | UI Framework & State | `MIT` | <https://github.com/vuejs/core> |
| **TanStack Virtual** | Virtualized Subtitle Table | `MIT` | <https://github.com/TanStack/virtual> |
| **Lucide Icons** (`lucide-vue-next`) | UI Vector Icons | `ISC` | <https://github.com/lucide-icons/lucide> |
| **Tokio** | Rust Async Runtime | `MIT` | <https://github.com/tokio-rs/tokio> |
| **Reqwest / Serde / Sha2** | Rust HTTP, Serialization & Hashing | `MIT` OR `Apache-2.0` | <https://crates.io/> |
| **rusqlite** (`bundled` SQLite) | Local Task & Config Persistence | `MIT` (SQLite: Public Domain) | <https://github.com/rusqlite/rusqlite> |
