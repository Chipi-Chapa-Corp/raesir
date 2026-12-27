"""Inspect and prepare a Steam Proton prefix before launching a game on Linux."""

import json
import os
import signal
import subprocess
import sys
import time

WINE_LOADERS = frozenset({
    "wine",
    "wine64",
    "wine-preloader",
    "wine64-preloader",
})

WINE_SYSTEM_EXECUTABLES = frozenset({
    "services.exe",
    "winedevice.exe",
    "plugplay.exe",
    "svchost.exe",
    "explorer.exe",
    "rpcss.exe",
    "tabtip.exe",
    "conhost.exe",
    "start.exe",
    "wineboot.exe",
    "xalia.exe",
    "steam.exe",
})

AUXILIARY_EXECUTABLES = frozenset({
    "cef_browser_process.exe",
    "cef_subprocess.exe",
    "wargamingerrormonitor.exe",
    "crashpad_handler",
    "crashpad_handler.exe",
    "crashreporter.exe",
    "crashreportclient.exe",
    "unitycrashhandler32.exe",
    "unitycrashhandler64.exe",
})

STEAM_CLIENT_EXECUTABLES = frozenset({
    "steam",
    "steamwebhelper",
})

EXCLUDED_CONTAINER_ENV = frozenset({
    "PWD",
    "SHLVL",
    "_",
    "WINEPREFIX",
    "WINEDLLPATH",
    "WINELOADER",
    "WINESERVER",
    "WINEDEBUG",
    "WINEDLLOVERRIDES",
    "WINEESYNC",
    "WINEFSYNC",
    "WINE_LARGE_ADDRESS_AWARE",
    "PROTON_VERB",
})


def norm_path(raw):
    if not raw:
        return None
    stripped = raw.rstrip("/")
    if not stripped:
        return "/"
    try:
        return os.path.realpath(stripped)
    except OSError:
        return stripped


def read_environ(directory):
    env = {}
    with open(directory + "/environ", "rb") as source:
        for entry in source.read(1024 * 1024).split(b"\0"):
            if b"=" not in entry:
                continue
            key, value = entry.split(b"=", 1)
            env[os.fsdecode(key)] = os.fsdecode(value)
    return env


def read_flatpak_info(directory):
    info_path = directory + "/root/.flatpak-info"
    try:
        with open(info_path, "r", encoding="utf-8", errors="replace") as source:
            text = source.read(64 * 1024)
    except OSError:
        return None
    info = {}
    section = None
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("[") and line.endswith("]"):
            section = line[1:-1]
            continue
        if "=" not in line:
            continue
        key, value = line.split("=", 1)
        if section == "Application" and key == "name":
            info["app"] = value
        elif section == "Instance" and key in ("instance-id", "runtime-path", "app-path"):
            info[key] = value
    return info if "instance-id" in info else None


def container_gl_healthy(directory):
    gl_dir = directory + "/root/run/parent/usr/lib/x86_64-linux-gnu/GL"
    try:
        if not os.path.isdir(gl_dir):
            return True
        for entry in os.scandir(gl_dir):
            try:
                if os.stat(entry.path).st_nlink == 0:
                    return False
            except OSError:
                return False
    except OSError:
        return True
    return True


def wine_exe_name(directory):
    try:
        with open(directory + "/cmdline", "rb") as source:
            command = os.fsdecode(source.read(4096).split(b"\0", 1)[0]).strip().strip('"').replace("\\", "/")
    except OSError:
        return ""
    return os.path.basename(command).lower()


def scan_processes(target_paths):
    uid = os.getuid()
    self_pid = os.getpid()
    parent_pid = os.getppid()
    matched = []
    steam_client_instances = set()
    instance_compats = {}
    for row in os.scandir("/proc"):
        if not row.name.isascii() or not row.name.isdecimal():
            continue
        pid = int(row.name)
        if pid in (self_pid, parent_pid):
            continue
        directory = "/proc/" + row.name
        try:
            if os.stat(directory).st_uid != uid:
                continue
            with open(directory + "/stat", "rb") as source:
                stat = source.read().rsplit(b") ", 1)[1].split()
            if stat[0] in (b"Z", b"X"):
                continue
            started = int(stat[19])
            exe = os.readlink(directory + "/exe")
            env = read_environ(directory)
        except (OSError, ValueError, IndexError):
            continue

        exe_name = os.path.basename(exe)
        fp_info = read_flatpak_info(directory)
        instance_id = fp_info.get("instance-id") if fp_info else None
        if instance_id and exe_name in STEAM_CLIENT_EXECUTABLES:
            steam_client_instances.add(instance_id)

        env_compat = norm_path(env.get("STEAM_COMPAT_DATA_PATH"))
        env_prefix = norm_path(env.get("WINEPREFIX"))
        if instance_id and env_compat:
            instance_compats.setdefault(instance_id, set()).add(env_compat)

        if env_compat not in target_paths and env_prefix not in target_paths:
            continue

        is_wine = exe_name in WINE_LOADERS
        matched.append({
            "pid": int(row.name),
            "started": started,
            "directory": directory,
            "exe": exe,
            "exe_name": exe_name,
            "is_wineserver": exe_name == "wineserver",
            "is_wine": is_wine,
            "is_pv_adverb": exe_name == "pv-adverb",
            "wine_exe": wine_exe_name(directory) if is_wine else "",
            "flatpak": fp_info,
            "env": env,
        })
    return matched, steam_client_instances, instance_compats


def is_steam_runtime_container(fp_info, flatpak_app):
    if not fp_info or fp_info.get("app") != flatpak_app:
        return False
    runtime_path = fp_info.get("runtime-path", "")
    return "SteamLinuxRuntime" in runtime_path or "pressure-vessel" in runtime_path


def send_signal_checked(pid, started, sig):
    if not hasattr(os, "pidfd_open") or not hasattr(signal, "pidfd_send_signal"):
        return
    try:
        fd = os.pidfd_open(pid)
    except ProcessLookupError:
        return
    try:
        with open(f"/proc/{pid}/stat", "rb") as source:
            stat = source.read().rsplit(b") ", 1)[1].split()
        if stat[0] not in (b"Z", b"X") and int(stat[19]) == started:
            signal.pidfd_send_signal(fd, sig)
    except (OSError, ValueError, IndexError, ProcessLookupError):
        pass
    finally:
        os.close(fd)


def pid_alive(pid, started):
    try:
        with open(f"/proc/{pid}/stat", "rb") as source:
            stat = source.read().rsplit(b") ", 1)[1].split()
        return stat[0] not in (b"Z", b"X") and int(stat[19]) == started
    except (OSError, ValueError, IndexError):
        return False


def wait_gone(procs, timeout):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if not any(pid_alive(p["pid"], p["started"]) for p in procs):
            return True
        time.sleep(0.05)
    return not any(pid_alive(p["pid"], p["started"]) for p in procs)


def cleanup_prefix(matched, steam_client_instances, instance_compats, compat, flatpak_app):
    # Give a live wineserver a chance to shut down cleanly and unlink its socket.
    servers = [p for p in matched if p["is_wineserver"]]
    for server in servers:
        send_signal_checked(server["pid"], server["started"], signal.SIGTERM)
    if servers and wait_gone(matched, 1.5):
        return

    # Stop dedicated Flatpak containers that belong exclusively to this prefix.
    kill_instances = set()
    for proc in matched:
        fp_info = proc["flatpak"]
        if not fp_info:
            continue
        fp_app = fp_info.get("app")
        if flatpak_app:
            if fp_app != flatpak_app:
                continue
        elif not is_steam_runtime_container(fp_info, fp_app):
            continue
        instance = fp_info["instance-id"]
        if instance in steam_client_instances:
            continue
        compats = instance_compats.get(instance, set())
        if compats and compats != {compat}:
            continue
        kill_instances.add(instance)
    for instance in sorted(kill_instances):
        try:
            subprocess.run(
                ["flatpak", "kill", instance],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=5,
                check=False,
            )
        except (OSError, subprocess.SubprocessError):
            pass
    if kill_instances and wait_gone(matched, 2.0):
        return

    # Signal any remaining prefix processes (e.g. non-Flatpak wedged Wine procs).
    survivors = [
        p for p in matched
        if pid_alive(p["pid"], p["started"])
        and (p["is_wine"] or p["is_wineserver"] or p["is_pv_adverb"])
    ]
    for proc in survivors:
        fp_info = proc["flatpak"]
        if fp_info and fp_info.get("instance-id") in steam_client_instances:
            continue
        send_signal_checked(proc["pid"], proc["started"], signal.SIGTERM)
    if survivors and wait_gone(survivors, 1.0):
        return
    for proc in survivors:
        fp_info = proc["flatpak"]
        if fp_info and fp_info.get("instance-id") in steam_client_instances:
            continue
        if pid_alive(proc["pid"], proc["started"]):
            send_signal_checked(proc["pid"], proc["started"], signal.SIGKILL)
    wait_gone(survivors, 1.0)


def filter_container_env(env):
    return {
        key: value
        for key, value in env.items()
        if key and key not in EXCLUDED_CONTAINER_ENV and "\0" not in key and "\0" not in value
    }


def wineserver_matches(server, expected_wineserver):
    if not expected_wineserver:
        return True
    exe = server["exe"]
    if exe.endswith(" (deleted)"):
        return False
    return norm_path(exe) == expected_wineserver


def remaining_count(matched):
    return sum(
        1
        for p in matched
        if (p["is_wineserver"] or p["is_wine"] or p["is_pv_adverb"])
        and pid_alive(p["pid"], p["started"])
    )


def run(request):
    raw_compat = norm_path(request.get("compat"))
    if not raw_compat or raw_compat == "/" or not os.path.isdir(raw_compat):
        return {"action": "launch_fresh", "cleaned": False, "remaining": 0}
    if os.path.basename(raw_compat) == "pfx":
        compat = norm_path(os.path.dirname(raw_compat))
        prefix = raw_compat
    else:
        compat = raw_compat
        prefix = norm_path(os.path.join(raw_compat, "pfx"))
    target_paths = {p for p in (compat, prefix) if p and p != "/"}
    flatpak_app = request.get("flatpak_app")
    inspect_only = bool(request.get("inspect_only"))
    force_cleanup = bool(request.get("force_cleanup"))
    expected_wineserver = norm_path(request.get("expected_wineserver"))

    matched, steam_client_instances, instance_compats = scan_processes(target_paths)
    if not matched:
        return {"action": "launch_fresh", "cleaned": False, "remaining": 0}

    if force_cleanup:
        if not inspect_only:
            cleanup_prefix(matched, steam_client_instances, instance_compats, compat, flatpak_app)
        return {
            "action": "launch_fresh",
            "cleaned": not inspect_only,
            "stale": True,
            "remaining": remaining_count(matched),
        }

    servers = [p for p in matched if p["is_wineserver"]]
    has_active_app = any(
        p["is_wine"]
        and p["wine_exe"]
        and p["wine_exe"] not in WINE_SYSTEM_EXECUTABLES
        and p["wine_exe"] not in AUXILIARY_EXECUTABLES
        for p in matched
    )
    server_compatible = bool(servers) and all(
        wineserver_matches(server, expected_wineserver) for server in servers
    )

    if server_compatible and has_active_app:
        server = servers[0]
        if not flatpak_app:
            return {"action": "launch_fresh", "cleaned": False, "remaining": 0}
        fp_info = server["flatpak"]
        if not is_steam_runtime_container(fp_info, flatpak_app):
            return {
                "action": "error",
                "message": "Another Steam container is already using this Proton prefix. Close it in Steam and try again.",
            }
        if not container_gl_healthy(server["directory"]):
            return {
                "action": "error",
                "message": "A running background session for this prefix has outdated Flatpak graphics drivers after an update. Close the game client (such as Wargaming Game Center) and try again.",
            }
        instance = fp_info["instance-id"]
        adverb = next(
            (
                p for p in matched
                if p["is_pv_adverb"]
                and p["flatpak"]
                and p["flatpak"].get("instance-id") == instance
            ),
            server,
        )
        env = filter_container_env(adverb["env"])
        if "XDG_RUNTIME_DIR" in server["env"]:
            env["XDG_RUNTIME_DIR"] = server["env"]["XDG_RUNTIME_DIR"]
        return {
            "action": "enter_container",
            "instance": instance,
            "env": env,
        }

    # Either wineserver died leaving wedged processes behind, a different
    # Wine/Proton version's wineserver is holding this prefix, or only Wine
    # daemons and orphaned helpers remain with no active game or launcher.
    if not inspect_only:
        cleanup_prefix(matched, steam_client_instances, instance_compats, compat, flatpak_app)
    return {
        "action": "launch_fresh",
        "cleaned": not inspect_only,
        "stale": True,
        "remaining": remaining_count(matched),
    }


try:
    print(json.dumps({"data": run(json.load(sys.stdin))}))
except (OSError, RuntimeError, ValueError) as error:
    print(json.dumps({"error": str(error)}))
