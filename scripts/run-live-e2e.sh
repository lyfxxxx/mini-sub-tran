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

ENV_FILE="$REPO_ROOT/.env.live.local"
EXAMPLE_FILE="$REPO_ROOT/.env.live.example"
ENV_FILE_EXISTS=0

if [ -f "$ENV_FILE" ]; then
  ENV_FILE_EXISTS=1
  while IFS= read -r raw_line || [ -n "$raw_line" ]; do
    line="${raw_line%$'\r'}"
    line="${line#"${line%%[![:space:]]*}"}"
    line="${line%"${line##*[![:space:]]}"}"

    if [ -z "$line" ] || [[ "$line" == \#* ]]; then
      continue
    fi
    if [[ "$line" =~ ^export[[:space:]]+(.*)$ ]]; then
      line="${BASH_REMATCH[1]}"
      line="${line#"${line%%[![:space:]]*}"}"
    fi
    if [[ "$line" != *=* ]]; then
      continue
    fi

    key="${line%%=*}"
    raw_val="${line#*=}"
    key="${key#"${key%%[![:space:]]*}"}"
    key="${key%"${key##*[![:space:]]}"}"
    raw_val="${raw_val#"${raw_val%%[![:space:]]*}"}"

    if [ -z "$key" ] || ! [[ "$key" =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]]; then
      continue
    fi

    in_quote=""
    just_closed_quote=0
    prev_was_ws=1
    cut_idx="${#raw_val}"
    for ((i = 0; i < ${#raw_val}; i++)); do
      ch="${raw_val:$i:1}"
      if [ -n "$in_quote" ]; then
        if [ "$ch" = "$in_quote" ]; then
          in_quote=""
          just_closed_quote=1
          prev_was_ws=0
        fi
        continue
      fi
      if [ "$ch" = "#" ] && { [ "$prev_was_ws" -eq 1 ] || [ "$just_closed_quote" -eq 1 ]; }; then
        cut_idx="$i"
        break
      fi
      if [ "$i" -eq 0 ] && { [ "$ch" = '"' ] || [ "$ch" = "'" ]; }; then
        in_quote="$ch"
        prev_was_ws=0
      elif [[ "$ch" =~ [[:space:]] ]]; then
        prev_was_ws=1
      else
        prev_was_ws=0
        just_closed_quote=0
      fi
    done

    val="${raw_val:0:$cut_idx}"
    val="${val%"${val##*[![:space:]]}"}"

    if [ "${#val}" -ge 2 ]; then
      if [[ "$val" == \"*\" ]] || [[ "$val" == \'*\' ]]; then
        val="${val:1:${#val}-2}"
      fi
    fi

    existing_val="$(printenv "$key" 2>/dev/null || true)"
    if [ -z "$existing_val" ]; then
      export "$key=$val"
    fi
  done < "$ENV_FILE"
fi

MISSING_VARS=()
for var_name in LIVE_LLM_BASE_URL LIVE_LLM_API_KEY LIVE_LLM_MODEL; do
  existing_val="$(printenv "$var_name" 2>/dev/null || true)"
  if [ -z "$existing_val" ]; then
    MISSING_VARS+=("$var_name")
  fi
done

if [ "${#MISSING_VARS[@]}" -gt 0 ]; then
  if [ "$ENV_FILE_EXISTS" -eq 0 ]; then
    echo "[ERROR] Missing required environment variables: ${MISSING_VARS[*]}" >&2
    echo "        '.env.live.local' was not found." >&2
    echo "        Copy '.env.live.example' ($EXAMPLE_FILE) to '.env.live.local' and fill in your LLM endpoint, API key, and model." >&2
  else
    echo "[ERROR] Missing or empty required variables in '.env.live.local': ${MISSING_VARS[*]}" >&2
    echo "        Check '.env.live.example' for required variable formats." >&2
  fi
  exit 1
fi

ARTIFACTS_ROOT="$REPO_ROOT/target/live-e2e-artifacts"
BEFORE_DIRS=""
if [ -d "$ARTIFACTS_ROOT" ]; then
  BEFORE_DIRS="$(ls -1 "$ARTIFACTS_ROOT" 2>/dev/null || true)"
fi

FILTER="${1:-}"
CARGO_ARGS=(test -p mini-sub-core --test live_e2e)
if [ -n "$FILTER" ]; then
  CARGO_ARGS+=("$FILTER")
fi
CARGO_ARGS+=(-- --ignored --nocapture)

echo "[INFO] Running live E2E suite (model=${LIVE_LLM_MODEL}, base_url=${LIVE_LLM_BASE_URL})..."
cargo "${CARGO_ARGS[@]}"

echo ""
echo "[PASS] Live E2E suite completed."
if [ -d "$ARTIFACTS_ROOT" ]; then
  FOUND_NEW=0
  while IFS= read -r entry; do
    [ -z "$entry" ] && continue
    [ -d "$ARTIFACTS_ROOT/$entry" ] || continue
    if ! printf '%s\n' "$BEFORE_DIRS" | grep -Fxq "$entry"; then
      FOUND_NEW=1
      echo "[ARTIFACT] Directory: $ARTIFACTS_ROOT/$entry"
      if [ -f "$ARTIFACTS_ROOT/$entry/report.md" ]; then
        echo "[REPORT]   $ARTIFACTS_ROOT/$entry/report.md"
      fi
    fi
  done < <(ls -1t "$ARTIFACTS_ROOT" 2>/dev/null || true)

  if [ "$FOUND_NEW" -eq 0 ]; then
    while IFS= read -r entry; do
      [ -z "$entry" ] && continue
      [ -d "$ARTIFACTS_ROOT/$entry" ] || continue
      echo "[ARTIFACT] Directory: $ARTIFACTS_ROOT/$entry"
      if [ -f "$ARTIFACTS_ROOT/$entry/report.md" ]; then
        echo "[REPORT]   $ARTIFACTS_ROOT/$entry/report.md"
      fi
    done < <(ls -1t "$ARTIFACTS_ROOT" 2>/dev/null | head -n 2 || true)
  fi
fi
