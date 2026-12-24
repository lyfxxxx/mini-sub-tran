# ASR Config & Local Model Download Redesign Plan

**Date**: 2026-12-24  
**Branch**: `feat/asr-config-redesign`

## Tasks

1. **Backend & Manifest Schema**
   - [ ] Normalize version-encoded GGML `ftype` (`>= 1000`) in `crates/core/src/asr/ggml.rs` with unit tests.
   - [ ] Add optional `category` & `recommended_languages` to `AssetEntry` in `crates/core/src/downloader/manifest.rs`.
   - [ ] Mirror fields on `DownloadableAssetDto` and extract dotted-version-only `parse_whisper_cli_version_output` in `src-tauri/src/commands/assets.rs` with unit tests.
   - [ ] Update `assets/manifest.example.json` (flat general picks + 6 language-specific picks, zero `"官方"` wording).
   - [ ] Extend `scripts/verify-manifest.mjs` to validate `category` and `recommended_languages`.
   - [ ] Sync `src/bindings.ts` with optional `category` and `recommended_languages`.
2. **Frontend Utils, CSS, i18n & Mock**
   - [ ] Add `formatQuantizationLabel`, `shouldShowOfficialTier`, `formatLocalModelOptionLabel` in `src/utils/format.ts`.
   - [ ] Add `.clarity-switch[aria-checked='true']` fallback in `src/styles/theme.css`.
   - [ ] Fix nested keys, remove `"官方"` / `"official"`, and add new keys identically across all 4 locale JSONs.
   - [ ] Sync `src/mocks/tauriMock.ts` download catalog.
3. **UI Components**
   - [ ] Redesign `src/components/config-modules/AsrConfigModule.vue`.
   - [ ] Redesign `src/components/config-modules/asr-modals/DownloadWhisperModelsModal.vue`.
4. **Tests & Verification**
   - [ ] Update/add tests in `src/__tests__/gate_components.spec.ts` and `src/__tests__/format.spec.ts`.
   - [ ] Run `check:workflow -- --tier=L3`, `check:ui`, `verify-manifest.mjs`, `typecheck`, `test:unit`, `cargo test`, and ASR/onboarding/gates E2E specs.
