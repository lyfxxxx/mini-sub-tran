#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

if [ -d "$HOME/.cargo/bin" ]; then
  case ":$PATH:" in
    *":$HOME/.cargo/bin:"*) ;;
    *) export PATH="$HOME/.cargo/bin:$PATH" ;;
  esac
fi

TARGET="${1:-1}"

run_step() {
  local name="$1"
  shift
  if "$@"; then
    echo "[PASS] $name"
  else
    local code=$?
    echo "[FAIL] $name (exit code $code)"
    exit "$code"
  fi
}

check_core_zero_tauri() {
  local tree_output
  if ! tree_output="$(cargo tree -p mini-sub-core 2>&1)"; then
    echo "$tree_output"
    echo "[FAIL] G1-1 core-zero-tauri-dep"
    exit 1
  fi

  local stripped
  stripped="$(printf '%s\n' "$tree_output" | sed -E 's/[[:space:]]+\([^)]+\)$//')"
  if printf '%s\n' "$stripped" | grep -qiE '(^|[^[:alnum:]_])tauri(-|[^[:alnum:]_]|$)'; then
    echo "[FAIL] G1-1 core-zero-tauri-dep: forbidden tauri dependency detected"
    printf '%s\n' "$stripped" | grep -iE '(^|[^[:alnum:]_])tauri(-|[^[:alnum:]_]|$)'
    exit 1
  fi
  echo "[PASS] G1-1 core-zero-tauri-dep"
}

run_phase1() {
  local with_fake_whisper="${1:-0}"
  check_core_zero_tauri
  run_step "cargo fmt --check" cargo fmt --all -- --check
  run_step "cargo clippy" cargo clippy --workspace --all-targets -- -D warnings
  if [ "$with_fake_whisper" = "1" ]; then
    run_step "cargo build -p fake-whisper" cargo build -p fake-whisper
  fi
  run_step "cargo test -p mini-sub-core" cargo test -p mini-sub-core
}

run_phase2() {
  run_step "gate_phase2_pipeline" cargo test -p mini-sub-core --test gate_phase2_pipeline
}

run_phase3() {
  run_step "G3-1 specta & app tests" cargo test -p mini-sub-tran-app
  run_step "G3-UI check:ui" pnpm check:ui
  run_step "G3-WF check:workflow" pnpm check:workflow
  run_step "pnpm typecheck" pnpm typecheck
  run_step "pnpm test:unit" pnpm test:unit
  run_step "pnpm test:e2e" pnpm test:e2e
  run_step "pnpm build" pnpm build
}

run_phase_all() {
  run_step "G4-1 verify-manifest" node scripts/verify-manifest.mjs assets/manifest.example.json
  for license_file in "LICENSES/GPL-2.0.txt" "LICENSES/THIRD_PARTY_LICENSES.md"; do
    if [ ! -s "$license_file" ]; then
      echo "[FAIL] G4-2 license-check: $license_file missing or empty"
      exit 1
    fi
  done
  echo "[PASS] G4-2 license-check (GPL-2.0.txt + THIRD_PARTY_LICENSES.md)"
  run_step "cargo check --workspace --all-targets" cargo check --workspace --all-targets
}

case "$TARGET" in
  fast)
    check_core_zero_tauri
    run_step "cargo test --lib" cargo test -p mini-sub-core --lib
    if [ -f "package.json" ]; then
      run_step "G3-UI check:ui" pnpm check:ui
      run_step "G3-WF check:workflow" pnpm check:workflow
      run_step "pnpm test:unit" pnpm test:unit
    fi
    ;;
  1)
    run_phase1
    ;;
  2)
    run_phase1 1
    run_phase2
    ;;
  3)
    run_phase1 1
    run_phase2
    run_phase3
    ;;
  all)
    run_phase1 1
    run_phase2
    run_phase3
    run_phase_all
    ;;
  *)
    echo "Usage: $0 [fast|1|2|3|all]" >&2
    exit 2
    ;;
esac
