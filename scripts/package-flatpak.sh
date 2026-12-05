#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

# Vendor the locked dependency graph before entering the networkless SDK build.
# Use a staging tree so neither target/ nor the repository's Git data is copied.
mkdir -p dist
stage=dist/flatpak-source
build_dir=dist/flatpak-build
state_dir="${RAESIR_FLATPAK_STATE_DIR:-dist/flatpak-state}"
repo_dir=dist/flatpak-repo
cache_options=()
scratch_dirs=("$stage" "$build_dir" "$repo_dir")
if [[ -z "${RAESIR_FLATPAK_STATE_DIR:-}" ]]; then
  scratch_dirs+=("$state_dir")
  cache_options+=(--disable-cache)
fi
cleanup() { rm -rf -- "${scratch_dirs[@]}"; }
trap cleanup EXIT
cleanup
mkdir -p "$stage/.cargo"
cp -a Cargo.toml Cargo.lock LICENSE "$stage/"
cp -a native backend static build scripts "$stage/"
vendor_dir="$stage/vendor"
vendor_target="vendor"
vendor_mount=""
if [[ -n "${RAESIR_FLATPAK_STATE_DIR:-}" ]]; then
  mkdir -p "$state_dir"
  vendor_dir="$state_dir/vendor"
  vendor_stamp="$state_dir/vendor.lock.sha256"
  vendor_config="$state_dir/vendor.config.toml"
  lock_hash="$(sha256sum Cargo.lock | awk '{print $1}')"
  if [[ ! -d "$vendor_dir" || ! -f "$vendor_config" || "$(cat "$vendor_stamp" 2>/dev/null || true)" != "$lock_hash" ]]; then
    rm -rf -- "$vendor_dir"
    cargo vendor --locked --versioned-dirs "$vendor_dir" > "$vendor_config"
    printf '%s\n' "$lock_hash" > "$vendor_stamp"
  fi
  cp "$vendor_config" "$stage/.cargo/config.toml"
  vendor_target="/run/raesir-vendor"
  vendor_mount="$(realpath -- "$vendor_dir")"
else
  cargo vendor --locked --versioned-dirs "$vendor_dir" > "$stage/.cargo/config.toml"
fi
# cargo vendor prints a host path; the SDK needs a path valid inside the sandbox.
python3 - "$stage/.cargo/config.toml" "$vendor_target" <<'PY'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
target = sys.argv[2]
lines = path.read_text().splitlines()
path.write_text('\n'.join(f'directory = "{target}"' if line.startswith('directory = ') else line for line in lines) + '\n')
PY
manifest=build/com.chipichapa.raesir.json
cargo_target=""
if [[ -n "${RAESIR_FLATPAK_STATE_DIR:-}" ]]; then
  mkdir -p "$state_dir/cargo-target"
  cargo_target="$(realpath -- "$state_dir/cargo-target")"
fi
if [[ -n "$cargo_target" || -n "${RAESIR_NEXUS_OAUTH_CLIENT_ID:-}" || -n "${RAESIR_NEXUS_OAUTH_REDIRECT_URI:-}" || -n "${RAESIR_NEXUS_OAUTH_SCOPE:-}" ]]; then
  # Flatpak Builder uses the manifest path to identify its module cache.
  cached_manifest="dist/${manifest##*/}"
  scratch_dirs+=("$cached_manifest")
  # Only the launcher build needs access to the compiled Rust dependencies.
  python3 - "$manifest" "$cached_manifest" "$cargo_target" "$vendor_mount" <<'PY'
import json, os, pathlib, sys
source, destination = map(pathlib.Path, sys.argv[1:3])
manifest = json.loads(source.read_text())
launcher = next(module for module in manifest["modules"] if module["name"] == "raesir")
options = launcher.setdefault("build-options", {})
env = options.setdefault("env", {})
if sys.argv[3]:
    target = "/run/raesir-cargo"
    env["CARGO_TARGET_DIR"] = target
    options.setdefault("build-args", []).append(f"--bind-mount={target}={sys.argv[3]}")
if sys.argv[4]:
    options.setdefault("build-args", []).append(f"--bind-mount=/run/raesir-vendor={sys.argv[4]}")
for key in ("RAESIR_NEXUS_OAUTH_CLIENT_ID", "RAESIR_NEXUS_OAUTH_REDIRECT_URI", "RAESIR_NEXUS_OAUTH_SCOPE"):
    if value := os.environ.get(key):
        env[key] = value
destination.write_text(json.dumps(manifest))
st = source.stat()
os.utime(destination, (st.st_atime, st.st_mtime))
PY
  manifest="$cached_manifest"
fi
flatpak-builder --force-clean --disable-rofiles-fuse "${cache_options[@]}" \
  --delete-build-dirs --state-dir="$state_dir" --repo="$repo_dir" \
  "$build_dir" "$manifest"
# Verify against the user's Platform, which has fewer libraries than the SDK.
flatpak build --runtime "$build_dir" sh -ec '
  /app/bin/raesir --version
  linkage="$(ldd /app/bin/raesir /app/lib/libmpv.so.2)"
  if printf "%s\n" "$linkage" | grep "not found"; then exit 1; fi
  test -f /usr/lib/x86_64-linux-gnu/libarchive.so.13
'
flatpak build-bundle --arch=x86_64 \
  --repo-url=https://chipi-chapa-corp.github.io/raesir/flatpak \
  --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
  "$repo_dir" dist/raesir-linux-x64.flatpak com.chipichapa.raesir stable
cp build/raesir.flatpakrepo dist/
