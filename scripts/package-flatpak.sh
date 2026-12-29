#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

# Vendor the locked dependency graph before entering the networkless SDK build.
# Use a staging tree so neither target/ nor the repository's Git data is copied.
mkdir -p dist
fast_mode="${RAESIR_FLATPAK_FAST:-0}"
stage=dist/flatpak-source
build_dir=dist/flatpak-build
state_dir="${RAESIR_FLATPAK_STATE_DIR:-dist/flatpak-state}"
repo_dir=dist/flatpak-repo
cache_options=()
scratch_dirs=("$stage" "$build_dir")
if [[ "$fast_mode" == "1" && -n "${RAESIR_FLATPAK_STATE_DIR:-}" ]]; then
  repo_dir="$state_dir/repo"
else
  scratch_dirs+=("$repo_dir")
fi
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
  lock_hash="$(python3 - <<'PY'
import hashlib, pathlib, re
text = pathlib.Path("Cargo.lock").read_text()
stripped = re.sub(
    r'(\[\[package\]\]\nname = "raesir(?:-backend)?"\nversion = ")[^"]+(")',
    r'\1WORKSPACE\2',
    text,
)
print(hashlib.sha256(stripped.encode()).hexdigest())
PY
)"
  if [[ ! -d "$vendor_dir" || ! -f "$vendor_config" || "$(cat "$vendor_stamp" 2>/dev/null || true)" != "$lock_hash" ]]; then
    rm -rf -- "$vendor_dir"
    cargo vendor --locked --versioned-dirs "$vendor_dir" > "$vendor_config"
    python3 - "$vendor_dir" <<'PY'
import os, sys
root = sys.argv[1]
t = int(os.path.getmtime(root))
for dirpath, _, filenames in os.walk(root):
    for name in filenames:
        p = os.path.join(dirpath, name)
        if not os.path.islink(p):
            os.utime(p, (t, t))
for dirpath, _, _ in os.walk(root, topdown=False):
    os.utime(dirpath, (t, t))
PY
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
  if [[ "$fast_mode" == "1" ]]; then
    mkdir -p "$state_dir/cargo-target-fast"
    cargo_target="$(realpath -- "$state_dir/cargo-target-fast")"
  else
    mkdir -p "$state_dir/cargo-target"
    cargo_target="$(realpath -- "$state_dir/cargo-target")"
  fi
fi
if [[ "$fast_mode" == "1" || -n "$cargo_target" || -n "${RAESIR_NEXUS_OAUTH_CLIENT_ID:-}" || -n "${RAESIR_NEXUS_OAUTH_REDIRECT_URI:-}" || -n "${RAESIR_NEXUS_OAUTH_SCOPE:-}" ]]; then
  # Flatpak Builder uses the manifest path to identify its module cache.
  cached_manifest="dist/${manifest##*/}"
  scratch_dirs+=("$cached_manifest")
  # Only the launcher build needs access to the compiled Rust dependencies.
  python3 - "$manifest" "$cached_manifest" "$cargo_target" "$vendor_mount" "$fast_mode" <<'PY'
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
if sys.argv[5] == "1":
    env["CARGO_INCREMENTAL"] = "1"
    env["CARGO_PROFILE_RELEASE_LTO"] = "false"
    env["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"] = "256"
    env["CARGO_PROFILE_RELEASE_OPT_LEVEL"] = "2"
    env["CARGO_PROFILE_RELEASE_STRIP"] = "none"
    env["RUSTFLAGS"] = "-C link-arg=-B/usr/lib/sdk/rust-stable/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld -C link-arg=-fuse-ld=lld"
    options["no-debuginfo"] = True
for key in ("RAESIR_NEXUS_OAUTH_CLIENT_ID", "RAESIR_NEXUS_OAUTH_REDIRECT_URI", "RAESIR_NEXUS_OAUTH_SCOPE"):
    if value := os.environ.get(key):
        env[key] = value
destination.write_text(json.dumps(manifest))
st = source.stat()
os.utime(destination, (st.st_atime, st.st_mtime))
PY
  manifest="$cached_manifest"
fi
builder_extra=()
if [[ "$fast_mode" == "1" ]]; then
  builder_extra+=(--user --install)
fi
flatpak-builder --force-clean --disable-rofiles-fuse "${cache_options[@]}" "${builder_extra[@]}" \
  --delete-build-dirs --state-dir="$state_dir" --repo="$repo_dir" \
  "$build_dir" "$manifest"
if [[ -n "$cargo_target" && -d "$cargo_target/release/incremental" ]]; then
  python3 - "$cargo_target/release/incremental" <<'PY'
import pathlib, shutil, sys
inc = pathlib.Path(sys.argv[1])
for crate_dir in inc.iterdir():
    if not crate_dir.is_dir():
        continue
    sessions = sorted(
        (p for p in crate_dir.iterdir() if p.is_dir()),
        key=lambda p: p.stat().st_mtime,
        reverse=True,
    )
    for stale in sessions[1:]:
        shutil.rmtree(stale, ignore_errors=True)
PY
fi
if [[ "$fast_mode" == "1" ]]; then
  exit 0
fi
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
