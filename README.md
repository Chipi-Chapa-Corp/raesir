<div align="center">
  <img src="build/icon.svg" width="88" height="88" alt="Raesir">
  <h1>Raesir</h1>
  <p><strong>One native library for all your PC games — across Linux and Windows.</strong></p>

  <p>
    <a href="https://github.com/Chipi-Chapa-Corp/raesir/releases/latest">
      <img src="docs/download-button.svg" width="236" alt="Download Latest">
    </a>
  </p>

  <p>
    <a href="https://github.com/Chipi-Chapa-Corp/raesir/releases/latest/download/raesir-linux-x64.flatpak">Linux (Flatpak)</a>
    &nbsp;·&nbsp;
    <a href="https://github.com/Chipi-Chapa-Corp/raesir/releases/latest/download/raesir-windows-x64-setup.exe">Windows Installer</a>
    &nbsp;·&nbsp;
    <a href="https://github.com/Chipi-Chapa-Corp/raesir/releases">All Releases</a>
  </p>
</div>

<br>

<p align="center">
  <img src="docs/screenshots/library.webp" width="100%" alt="Raesir unified game library">
</p>

<p align="center">
  <img src="docs/screenshots/details.webp" width="48.5%" alt="Game details, reviews, ProtonDB, and achievements">&nbsp;&nbsp;<img src="docs/screenshots/statistics.webp" width="48.5%" alt="Playtime statistics, Steam Replay, and Year in review">
</p>

<br>

## Features

- **Every store in one place** — Steam, Epic Games, EA, Ubisoft Connect, Xbox & Game Pass, GOG, Wargaming, plus Heroic, Lutris, Bottles, and dual-boot libraries on another OS.
- **Rich game pages** — Artwork, trailers, screenshots, Steam reviews, ProtonDB ratings, Metacritic, HowLongToBeat, live player counts, and achievements.
- **Launch, install & update** — Manage installs, background updates, and downloads through your existing desktop clients.
- **Built-in mod manager** — Browse and install mods from Nexus Mods, Thunderstore, GameBanana, Steam Workshop, and ModWorkshop with isolated mod profiles.
- **Playtime statistics & Year in review** — Automatic playtime tracking across Steam and non-Steam games, native Steam Replay, and exportable summary cards.
- **Native & fast** — Built in Rust with GPUI for instant startup, smooth scrolling, and low memory usage.

## Install

Download the latest build from [GitHub Releases](https://github.com/Chipi-Chapa-Corp/raesir/releases/latest):

- **Linux** — Install the `.flatpak` bundle (`flatpak install raesir-linux-x64.flatpak`).
- **Windows** — Run `raesir-windows-x64-setup.exe`.

Keep your game clients installed and signed in; Raesir uses your existing libraries and launch tools.

## Build from source

With Rust installed:

```sh
cargo run --release
```

See [`build/README.md`](build/README.md) for Flatpak and Windows packaging instructions.

## License

[GNU General Public License v3.0](LICENSE).
