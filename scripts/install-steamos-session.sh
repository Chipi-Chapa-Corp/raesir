#!/usr/bin/env bash
set -euo pipefail

BIN_DIR="${HOME}/.local/bin"
SESSION_DIR="${HOME}/.local/share/wayland-sessions"
SESSION_SCRIPT="${BIN_DIR}/raesir-session"
DESKTOP_FILE="${SESSION_DIR}/raesir-deck.desktop"
GAMESCOPE_OVERRIDE_DIR="${HOME}/.config/gamescope-session-plus/sessions.d"
GAMESCOPE_OVERRIDE_FILE="${GAMESCOPE_OVERRIDE_DIR}/raesir"

resolve_raesir_cmd() {
    if command -v raesir >/dev/null 2>&1; then
        printf '%s' "$(command -v raesir) --console"
    elif [[ -x "${HOME}/.local/bin/raesir" ]]; then
        printf '%s' "${HOME}/.local/bin/raesir --console"
    elif command -v flatpak >/dev/null 2>&1 && flatpak info com.chipichapa.raesir >/dev/null 2>&1; then
        printf '%s' "flatpak run com.chipichapa.raesir --console"
    else
        printf '%s' "flatpak run com.chipichapa.raesir --console"
    fi
}

install_session() {
    local raesir_cmd
    raesir_cmd="$(resolve_raesir_cmd)"

    mkdir -p "${BIN_DIR}" "${SESSION_DIR}" "${GAMESCOPE_OVERRIDE_DIR}"

    cat > "${SESSION_SCRIPT}" <<EOF
#!/usr/bin/env bash
set -euo pipefail

export RAESIR_CONSOLE=1
export XDG_CURRENT_DESKTOP=gamescope
export SDL_VIDEODRIVER=wayland

if command -v steam >/dev/null 2>&1 && ! pgrep -x steam >/dev/null 2>&1; then
    steam -silent -nochatui -nofriendsui >/dev/null 2>&1 &
fi

if command -v gamescope >/dev/null 2>&1; then
    exec gamescope -W 1280 -H 800 -f -- ${raesir_cmd}
fi

exec ${raesir_cmd}
EOF
    chmod +x "${SESSION_SCRIPT}"

    cat > "${GAMESCOPE_OVERRIDE_FILE}" <<EOF
CLIENTCMD="${raesir_cmd}"
EOF

    cat > "${DESKTOP_FILE}" <<EOF
[Desktop Entry]
Name=Raesir Deck Mode
Comment=Launch Raesir as a standalone Gamescope console shell
Exec=${SESSION_SCRIPT}
Type=Application
DesktopNames=gamescope
EOF

    printf 'Installed Raesir Deck session files:\n'
    printf '  %s\n' "${SESSION_SCRIPT}"
    printf '  %s\n' "${DESKTOP_FILE}"
    printf '  %s\n' "${GAMESCOPE_OVERRIDE_FILE}"
    printf '\nTo switch SDDM default session on SteamOS (survives A/B updates via /etc overlay):\n'
    printf '  sudo mkdir -p /etc/sddm.conf.d\n'
    printf '  printf "[Autologin]\\nSession=raesir-deck.desktop\\n[Wayland]\\nSessionDir=%s,/usr/share/wayland-sessions\\n" "%s" | sudo tee /etc/sddm.conf.d/99-raesir.conf\n' "${SESSION_DIR}" "${SESSION_DIR}"
    printf '\nTo revert to stock Steam Gaming Mode:\n'
    printf '  %s --uninstall\n' "$0"
}

uninstall_session() {
    rm -f "${SESSION_SCRIPT}" "${DESKTOP_FILE}" "${GAMESCOPE_OVERRIDE_FILE}"
    if [[ -f /etc/sddm.conf.d/99-raesir.conf ]]; then
        printf 'Removing /etc/sddm.conf.d/99-raesir.conf (requires sudo)...\n'
        sudo rm -f /etc/sddm.conf.d/99-raesir.conf
    fi
    printf 'Removed Raesir Deck session files.\n'
}

case "${1:-install}" in
    install|--install)
        install_session
        ;;
    uninstall|--uninstall)
        uninstall_session
        ;;
    *)
        printf 'Usage: %s [--install|--uninstall]\n' "$0" >&2
        exit 2
        ;;
esac
