#!/usr/bin/env sh
set -eu

main() {
  REPO="${FORAGER_RELEASE_REPO:-systematic-long-short/openforage}"
  FORAGER_DIR="${FORAGER_INSTALL_ROOT:-$HOME/.forager}"
  INSTALL_DIR="${FORAGER_INSTALL_DIR:-$FORAGER_DIR/bin}"
  RELEASES_DIR="${FORAGER_DIR}/releases"
  CURRENT_LINK="${FORAGER_DIR}/current"
  VENV_DIR="${FORAGER_VENV_DIR:-$FORAGER_DIR/venv}"
  ENV_FILE="${FORAGER_ENV_FILE:-$FORAGER_DIR/env}"
  BWRAP_DEST="/usr/local/lib/forager/bwrap"
  APPARMOR_PROFILE="/etc/apparmor.d/forager-bwrap"

  RAW_OS=$(uname -s | tr '[:upper:]' '[:lower:]')
  RAW_ARCH=$(uname -m)
  case "$RAW_OS" in
    linux) OS="linux" ;;
    darwin) OS="macos" ;;
    *)
      echo "Unsupported operating system: ${RAW_OS} (supported: Linux x86_64/arm64, macOS arm64/x86_64)" >&2
      exit 2
      ;;
  esac
  case "$RAW_ARCH" in
    x86_64|amd64) ARCH="x86_64" ;;
    arm64|aarch64) ARCH="arm64" ;;
    *)
      echo "Unsupported architecture: ${RAW_ARCH} (supported: x86_64, arm64/aarch64)" >&2
      exit 2
      ;;
  esac

  ASSET="forager-${OS}-${ARCH}.tar.gz"
  BASE_URL="${FORAGER_DOWNLOAD_BASE:-https://github.com/${REPO}/releases/latest/download}"

  sha256_file() {
    if command -v sha256sum >/dev/null 2>&1; then
      sha256sum "$1" | awk '{print tolower($1)}'
    elif command -v shasum >/dev/null 2>&1; then
      shasum -a 256 "$1" | awk '{print tolower($1)}'
    else
      echo "Neither sha256sum nor shasum is installed; cannot verify download integrity." >&2
      exit 3
    fi
  }

  find_python() {
    if [ -n "${FORAGER_BOOTSTRAP_PYTHON:-}" ]; then
      printf '%s\n' "$FORAGER_BOOTSTRAP_PYTHON"
      return 0
    fi
    for cand in python3.13 python3.12 python3.11 python3; do
      if command -v "$cand" >/dev/null 2>&1; then
        if "$cand" -c 'import sys; raise SystemExit(0 if sys.version_info >= (3, 11) else 1)' 2>/dev/null; then
          command -v "$cand"
          return 0
        fi
      fi
    done
    return 1
  }

  TMP=$(mktemp -d)
  trap 'rm -rf "$TMP"' EXIT

  if ! curl -fsSL "${BASE_URL}/SHA256SUMS" -o "${TMP}/SHA256SUMS"; then
    echo "Failed to download ${BASE_URL}/SHA256SUMS" >&2
    exit 4
  fi

  EXPECTED=$(awk -v f="${ASSET}" '$2 == f || $2 == "*" f { print tolower($1); exit }' "${TMP}/SHA256SUMS")
  if [ -z "$EXPECTED" ] || ! printf '%s' "$EXPECTED" | grep -Eq '^[0-9a-f]{64}$'; then
    echo "SHA256SUMS has no valid SHA-256 entry for ${ASSET}" >&2
    exit 3
  fi

  TARGET_BIN="${INSTALL_DIR}/forager"
  VENV_PY="${VENV_DIR}/bin/python"
  STAMP_FILE="${CURRENT_LINK}/.archive-sha256"
  if [ -x "$TARGET_BIN" ] && [ -x "${INSTALL_DIR}/forager-daemon" ] && [ -x "${INSTALL_DIR}/forager-supervisor" ] \
     && [ -f "$STAMP_FILE" ] && [ -f "$ENV_FILE" ] \
     && [ "$(cat "$STAMP_FILE" 2>/dev/null || true)" = "$EXPECTED" ]; then
    if [ "${FORAGER_SKIP_PYTHON_SETUP:-0}" = "1" ] || { [ -x "$VENV_PY" ] && "$VENV_PY" -c 'import openforage, forager_runtime' 2>/dev/null; }; then
      echo "Everything is current."
      exit 0
    fi
  fi

  echo "Downloading ${ASSET}..."
  if ! curl -fsSL "${BASE_URL}/${ASSET}" -o "${TMP}/${ASSET}"; then
    echo "Failed to download ${BASE_URL}/${ASSET}" >&2
    exit 4
  fi

  OBSERVED=$(sha256_file "${TMP}/${ASSET}")
  if [ "$OBSERVED" != "$EXPECTED" ]; then
    echo "SHA-256 mismatch for ${ASSET}: expected ${EXPECTED}, got ${OBSERVED}" >&2
    exit 3
  fi

  if [ "${FORAGER_VERIFY_ATTESTATION:-0}" = "1" ]; then
    if ! command -v gh >/dev/null 2>&1; then
      echo "FORAGER_VERIFY_ATTESTATION=1 requires GitHub CLI (gh) on PATH." >&2
      exit 3
    fi
    if ! gh attestation verify "${TMP}/${ASSET}" --repo "${REPO}" >/dev/null; then
      echo "SLSA v1.0 attestation verification failed for ${ASSET}; refusing install." >&2
      exit 3
    fi
    echo "✓ verified SLSA v1.0 provenance attestation"
  fi

  SHORT_SHA=$(printf '%s' "$EXPECTED" | cut -c1-12)
  STAGE_DIR="${TMP}/stage-${SHORT_SHA}"
  mkdir -p "$STAGE_DIR"
  if ! tar -xzf "${TMP}/${ASSET}" -C "$STAGE_DIR"; then
    echo "Failed to extract ${ASSET}; archive may be corrupt or truncated." >&2
    exit 3
  fi

  for req in bin/forager bin/forager-daemon bin/forager-supervisor commands.json runtime/pyproject.toml; do
    if [ ! -f "${STAGE_DIR}/${req}" ]; then
      echo "Archive ${ASSET} is missing required file ${req}; refusing partial install." >&2
      exit 3
    fi
  done

  chmod 0755 "${STAGE_DIR}/bin/forager" "${STAGE_DIR}/bin/forager-daemon" "${STAGE_DIR}/bin/forager-supervisor"
  printf '%s\n' "$EXPECTED" > "${STAGE_DIR}/.archive-sha256"

  if [ "${FORAGER_SKIP_PYTHON_SETUP:-0}" != "1" ]; then
    BOOTSTRAP_PY=$(find_python || true)
    if [ -z "$BOOTSTRAP_PY" ]; then
      echo "Python 3.11+ is required to install the Forager runtime and openforage library." >&2
      exit 3
    fi
    mkdir -p "$FORAGER_DIR"
    VENV_STAGE="${FORAGER_DIR}/venv.staging.$$"
    rm -rf "$VENV_STAGE"
    if ! "$BOOTSTRAP_PY" -m venv "$VENV_STAGE"; then
      rm -rf "$VENV_STAGE"
      echo "Failed to create Python virtual environment with ${BOOTSTRAP_PY} (install python3-venv if missing)." >&2
      exit 3
    fi
    PIP_EXTRA=""
    if [ -n "${FORAGER_PYPI_INDEX_URL:-}" ]; then
      PIP_EXTRA="--index-url ${FORAGER_PYPI_INDEX_URL}"
    fi
    # shellcheck disable=SC2086
    if ! "${VENV_STAGE}/bin/python" -m pip install --quiet --disable-pip-version-check --no-input ${PIP_EXTRA} "${STAGE_DIR}/runtime"; then
      rm -rf "$VENV_STAGE"
      echo "Failed to install Forager Python runtime and openforage library; no binaries were activated." >&2
      exit 4
    fi
    if ! "${VENV_STAGE}/bin/python" -c 'import openforage, forager_runtime, forager_skills' 2>/dev/null; then
      rm -rf "$VENV_STAGE"
      echo "Post-install Python verification failed; no binaries were activated." >&2
      exit 3
    fi
    if [ -d "$VENV_DIR" ]; then
      VENV_OLD="${FORAGER_DIR}/venv.old.$$"
      rm -rf "$VENV_OLD"
      mv "$VENV_DIR" "$VENV_OLD"
      mv "$VENV_STAGE" "$VENV_DIR"
      rm -rf "$VENV_OLD"
    else
      mv "$VENV_STAGE" "$VENV_DIR"
    fi
  fi

  mkdir -p "$RELEASES_DIR" "$INSTALL_DIR"
  RELEASE_TARGET="${RELEASES_DIR}/${SHORT_SHA}"
  rm -rf "${RELEASE_TARGET}.tmp"
  cp -R "$STAGE_DIR" "${RELEASE_TARGET}.tmp"
  rm -rf "$RELEASE_TARGET"
  mv "${RELEASE_TARGET}.tmp" "$RELEASE_TARGET"

  ln -sfn "$RELEASE_TARGET" "${CURRENT_LINK}.tmp"
  mv -Tf "${CURRENT_LINK}.tmp" "$CURRENT_LINK" 2>/dev/null || {
    rm -f "$CURRENT_LINK"
    ln -s "$RELEASE_TARGET" "$CURRENT_LINK"
  }

  for name in forager forager-daemon forager-supervisor; do
    cp "${CURRENT_LINK}/bin/${name}" "${INSTALL_DIR}/.${name}.tmp"
    chmod 0755 "${INSTALL_DIR}/.${name}.tmp"
    mv "${INSTALL_DIR}/.${name}.tmp" "${INSTALL_DIR}/${name}"
  done
  cp "${CURRENT_LINK}/commands.json" "${INSTALL_DIR}/.commands.json.tmp"
  mv "${INSTALL_DIR}/.commands.json.tmp" "${INSTALL_DIR}/commands.json"
  if [ -f "${CURRENT_LINK}/tools.json" ]; then
    cp "${CURRENT_LINK}/tools.json" "${INSTALL_DIR}/.tools.json.tmp"
    mv "${INSTALL_DIR}/.tools.json.tmp" "${INSTALL_DIR}/tools.json"
  fi

  printf 'export PATH="%s:$PATH"\n' "$INSTALL_DIR" > "$ENV_FILE"
  SOURCE_LINE=". \"$ENV_FILE\""
  PROFILE_UPDATED=0
  for PROFILE in "$HOME/.zshrc" "$HOME/.bashrc" "$HOME/.profile"; do
    if [ -f "$PROFILE" ] || [ "$PROFILE" = "$HOME/.profile" ]; then
      if ! grep -Fq "$ENV_FILE" "$PROFILE" 2>/dev/null; then
        printf '\n%s\n' "$SOURCE_LINE" >> "$PROFILE"
        PROFILE_UPDATED=1
      fi
      break
    fi
  done
  if [ "$PROFILE_UPDATED" -eq 1 ]; then
    echo "✓ path ${INSTALL_DIR} added to your shell profile (new shells)"
  fi

  EXISTING_FORAGER=$(command -v forager 2>/dev/null || true)
  if [ -n "$EXISTING_FORAGER" ] && [ "$EXISTING_FORAGER" != "$TARGET_BIN" ]; then
    echo "Note: another forager is earlier on PATH: ${EXISTING_FORAGER} (installed: ${TARGET_BIN})" >&2
  fi

  if [ "$OS" = "linux" ] && [ "${FORAGER_SKIP_SANDBOX_SETUP:-0}" != "1" ]; then
    if command -v bwrap >/dev/null 2>&1; then
      BWRAP_SRC=$(command -v bwrap)
      if [ "$(id -u)" -eq 0 ]; then
        mkdir -p "$(dirname "$BWRAP_DEST")"
        cp "$BWRAP_SRC" "$BWRAP_DEST"
        chmod 0755 "$BWRAP_DEST"
        APPARMOR_BIN=$(command -v apparmor_parser 2>/dev/null || { [ -x /usr/sbin/apparmor_parser ] && echo /usr/sbin/apparmor_parser; } || { [ -x /sbin/apparmor_parser ] && echo /sbin/apparmor_parser; } || true)
        if [ -d /etc/apparmor.d ] && [ -n "$APPARMOR_BIN" ]; then
          printf 'abi <abi/4.0>,\ninclude <tunables/global>\n\nprofile forager-bwrap %s flags=(unconfined) {\n  userns,\n}\n' "$BWRAP_DEST" > "$APPARMOR_PROFILE"
          "$APPARMOR_BIN" -r "$APPARMOR_PROFILE" || true
        fi
      elif command -v sudo >/dev/null 2>&1 && sudo -n true 2>/dev/null; then
        sudo -n mkdir -p "$(dirname "$BWRAP_DEST")"
        sudo -n cp "$BWRAP_SRC" "$BWRAP_DEST"
        sudo -n chmod 0755 "$BWRAP_DEST"
        APPARMOR_BIN=$(command -v apparmor_parser 2>/dev/null || { [ -x /usr/sbin/apparmor_parser ] && echo /usr/sbin/apparmor_parser; } || { [ -x /sbin/apparmor_parser ] && echo /sbin/apparmor_parser; } || true)
        if [ -d /etc/apparmor.d ] && [ -n "$APPARMOR_BIN" ]; then
          printf 'abi <abi/4.0>,\ninclude <tunables/global>\n\nprofile forager-bwrap %s flags=(unconfined) {\n  userns,\n}\n' "$BWRAP_DEST" | sudo -n tee "$APPARMOR_PROFILE" >/dev/null
          sudo -n "$APPARMOR_BIN" -r "$APPARMOR_PROFILE" || true
        fi
      else
        echo "Note: bwrap found at ${BWRAP_SRC}, but passwordless sudo is unavailable; sandbox setup skipped (forager runs safely with self-editing off until configured)." >&2
      fi
    else
      echo "Note: bubblewrap (bwrap) not installed; sandbox setup skipped (install bubblewrap for isolated self-editing)." >&2
    fi
  fi

  echo "✓ installed forager, forager-daemon, forager-supervisor, and Python runtime into ${FORAGER_DIR}"
  echo "Next: open a new terminal and run forager"
  echo "or, in this shell: ~/.forager/bin/forager start --headless --accept-terms"
  echo ""
  echo "To remove: delete ~/.forager and remove the ~/.forager/env line from your shell profile."
  echo "Your wallet (~/.openforage/data/wallet.key) and data stay until you delete them."
}

main "$@"
