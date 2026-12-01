# Distributables

`.github/workflows/build.yml` follows Sele's release workflow: pushes to `main`,
pull requests, and manual runs upload Windows x64 and Linux x64 artifacts. A
`v*` tag also publishes a GitHub release and the Flatpak update repository on
GitHub Pages. The tag, `native/Cargo.toml` version, and latest AppStream release
version must match. Enable **GitHub Actions** as the repository's Pages source
before the first tagged release.

Artifacts are `raesir-windows-x64-setup.exe`, `raesir-linux-x64.flatpak`, and
`raesir.flatpakrepo`. Like Sele, the Flatpak repository is unsigned and uses
HTTPS, and Windows installers are unsigned. No signing secrets are required.

## Linux

Install `flatpak`, `flatpak-builder`, `ostree`, Rust/Cargo, and these Flathub refs:

```sh
flatpak install flathub org.freedesktop.Platform//25.08 \
  org.freedesktop.Sdk//25.08 org.freedesktop.Sdk.Extension.rust-stable//25.08
./scripts/package-flatpak.sh
./scripts/package-flatpak-repository.sh
```

Cargo dependencies are vendored from `Cargo.lock`; compilation runs offline
inside the SDK, using its Rust extension and runtime ABI. CI runs backend tests
alongside the package builds, including their private D-Bus fixtures. Pages
publication waits for validation and the Flatpak build. The GitHub release
also waits for the Windows package.
The package includes libmpv with the software render API used by Raesir.
AVIF decoding and mod archive extraction use the runtime's dav1d and libarchive.
The manifest grants host filesystem and command access for game clients, with
explicit access to Flatpak clients' data directories. Client command wrappers
forward arguments through `flatpak-spawn --host`.
Partition discovery runs the host's `lsblk` through the same bridge. Mounts
and unmounts use the filtered system bus connection to UDisks, with the host
desktop handling authorization.

Local builds remove their temporary staging and build directories on exit. CI
restores the Flatpak modules and compiled Rust dependencies built against the
same SDK. Cargo uses its fingerprints to rebuild crates affected by source or
lockfile changes. Only tagged releases build the Pages repository in CI. Final
bundles and any Pages repository remain in ignored `dist/`.
Install a downloaded bundle with `flatpak install ./raesir-linux-x64.flatpak`.

## Windows

Use an **MSYS2 UCRT64** shell with these packages, matching CI:

```sh
pacman -S --needed git mingw-w64-ucrt-x86_64-{gcc,rust,cmake,ninja,pkgconf,python,dav1d,mpv,libarchive,nsis}
./scripts/package-windows.sh
```

The MSYS2 Rust compiler and DLLs use the same UCRT toolchain. Packaging follows
the executable's DLL imports and the dynamically loaded libmpv and libarchive
dependencies, includes their licenses, and checks library loading and the
executable version before building NSIS. The launcher executable is stripped
for distribution. The Windows tests share the release profile and dependency
cache with the installer build. CI can reuse compiled dependencies across
lockfile changes while the UCRT64 toolchain stays compatible. CI also silently
installs the result into a temporary directory and checks the installed
executable. Installation is per user, with Start menu/Desktop shortcuts and an
uninstaller. Uninstall keeps Raesir's user data and removes only shipped
files from the installation folder.

## Application identity and icon

The application ID is `com.chipichapa.raesir` on Linux, including the
Flatpak manifest, desktop entry, AppStream metadata, and native window grouping.
The executable and Cargo package are `raesir`.

For Nexus Mods browser sign-in (OAuth 2.0 with PKCE), set
`RAESIR_NEXUS_OAUTH_CLIENT_ID` to Raesir's registered OAuth client ID before
building (and optionally `RAESIR_NEXUS_OAUTH_REDIRECT_URI` /
`RAESIR_NEXUS_OAUTH_SCOPE`; default callback URI is
`http://127.0.0.1:41957/callback`). Release CI reads the GitHub Actions
repository variables of the same names. Nexus Mods issues the client ID through
its [application registration process](https://help.nexusmods.com/article/114-api-acceptable-use-policy).
A local debug build (or a review build with `--features nexus-review`) can
exercise the download flow before registration. Set
`RAESIR_NEXUS_TEST_API_KEY_FILE` to a private file containing the tester's
personal Nexus API key before launching that build. The key is read locally
for Nexus API requests. Release builds use the registered OAuth 2.0 flow.
Linux builds use Secret Service for the account credential and require the D-Bus
development package (`libdbus-1-dev` on Debian/Ubuntu, `dbus-devel` on Fedora).

`build/icon.svg` is the canonical original Raesir `æ` artwork.
The native window and Flatpak raster icon use `build/icon.png`. Windows executables,
Explorer, taskbar entries, shortcuts, and the installer use `build/icon.ico`,
which includes 16–256 px images. The Windows resource also supplies the application
name and file version. Both raster formats are committed, so release builds do
not need an SVG renderer. After editing the SVG, regenerate them with ImageMagick:

```sh
python3 scripts/generate-icons.py
python3 -m unittest discover -s scripts -p test_branding.py
```

Storage readers retain compatibility with previous application IDs so existing
settings, libraries, and mod profiles remain accessible. Repository and update
URLs use the actual GitHub repository path; changing the application name does
not change that hosted path.
