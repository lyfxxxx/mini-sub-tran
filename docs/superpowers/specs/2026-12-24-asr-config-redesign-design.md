# ASR Config & Local Model Download Redesign Spec

**Date**: 2026-12-24  
**Branch**: `feat/asr-config-redesign`  
**Workflow Tier**: L3 (cross-layer manifest DTO + backend fixes + frontend redesign)  
**Approved Prototype**: `docs/prototypes/asr-config-redesign-compare.html` (gitignored local reference)

## 1. Problem Statement & Design Goals

1. **Local inference engine (`whisper-cli`) card**:
   - Show a single clear emerald ready badge (`● 已就绪`) next to the title when installed; keep a status dot next to `whisper-cli` without repeating "已就绪" text.
   - Do not show fabricated `CUDA` backend labels (not exposed by `EngineStatusDto`).
   - Hide the primary download button when `whisper-cli` is already installed; place path, copy, open dir, change dir, import, and secondary redownload inside a collapsible details accordion.
   - Fix `whisper-cli --version` parsing so stray single integers (such as CUDA device counts) are never shown as `版本 1`.
2. **Configured model pool & GGML display**:
   - Normalize version-encoded GGML `ftype` values (e.g., `2008` → `Q5_0`, `2009` → `Q5_1`).
   - Deduplicate `display_name` vs `official_tier` when identical (never show `large-v3-turbo · large-v3-turbo`).
3. **Per-language routing & AUTO pre-detection**:
   - Highlight the mandatory fallback model with semantic tones (emerald configured / amber unset / rose missing bound local model).
   - Merge `AUTO 语种预探测` and `AUTO 三点一致性预探测` into one cohesive sub-box; disable and dim the 3-point switch when no probe model is available (`!whisperBinReady || !probe.available`).
   - Fix `.clarity-switch` interactivity by rendering real `<input type="checkbox">` controls (plus CSS fallback for `[aria-checked='true']`).
   - Remove the redundant `锁定语种` checkbox and help button from the UI while keeping `lock_detected_language` in backend serde/defaults for backward compatibility.
   - Support mainstream language choices (`zh`, `en`, `ja`, `ko`, `fr`, `de`, `es`, `ru`, `pt`, `it`, `yue`) when adding rules.
4. **Online model download modal**:
   - Fix broken nested i18n keys (`asr.modal.download.{resume,retry,archiveTitle}`).
   - Render detected hardware as a structured CPU / RAM / GPU list with a localized recommendation badge.
   - Remove the detached top Large v3 quantization bar and inline `[Q5_0 | FP16]` selection inside the Large v3 card.
   - Remove the collapsible archive section and display `Large v3 Turbo` flat in the main list with smart installed / variant-installed badges.
   - Classify strictly by functional category (`通用多语种` | `单语种专精`) with **zero** `"官方"` / `"official"` wording.
   - Drive language-specific recommendations from `manifest.json` (`category`, `recommended_languages`) and keep a compact manifest refresh control in the modal header.
5. **Minimal copy**: Remove redundant normal-state subtitles and explanatory filler across the redesigned ASR module and modal.

## 2. Backward-Compatible Schema Extensions

- `AssetEntry` (`crates/core/src/downloader/manifest.rs`):
  - `#[serde(default)] pub category: Option<String>` (`"general"` | `"language_specific"`)
  - `#[serde(default)] pub recommended_languages: Vec<String>`
- `DownloadableAssetDto` (`src-tauri/src/commands/assets.rs` & `src/bindings.ts`):
  - Mirror `category` and `recommended_languages` as optional/defaulted fields so v1/v2 manifests continue to deserialize cleanly.

## 3. Non-Goals

- No change to `whisper-cli` GPU backend probing in `EngineStatusDto`.
- No removal of `lock_detected_language` from Rust settings structs or routing resolver.
- No redesign of `BaseEnginesModule.vue` or `LlmConfigModule.vue`.
