"""Read only game executables and send a PID-bound quit request on Linux."""

import json
import os
import signal
import sys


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


def read_prefix(directory):
    with open(directory + "/environ", "rb") as source:
        for entry in source.read(1024 * 1024).split(b"\0"):
            if entry.startswith(b"WINEPREFIX="):
                return os.fsdecode(entry[len(b"WINEPREFIX="):])
    return None


def mapped_executable(directory, name):
    with open(directory + "/maps", "rb") as source:
        for line in source.read(4 * 1024 * 1024).splitlines():
            parts = line.split(None, 5)
            if len(parts) != 6:
                continue
            path = os.fsdecode(parts[5]).strip()
            if path.startswith("/") and os.path.basename(path).lower() == name and os.path.isfile(path):
                return os.path.realpath(path)
    return None


def wine_executable(directory, launcher):
    if os.path.basename(launcher) not in (
        "wine", "wine64", "wine-preloader", "wine64-preloader",
    ):
        return None
    with open(directory + "/cmdline", "rb") as source:
        command = os.fsdecode(source.read(4096).split(b"\0", 1)[0]).strip().strip('"').replace("\\", "/")
    if not command.lower().endswith(".exe"):
        return None
    name = os.path.basename(command).lower()
    resolved = None
    if command[1:3] == ":/":
        drive = command[0].lower()
        if drive == "z":
            resolved = command[2:]
        else:
            prefix = read_prefix(directory)
            if prefix:
                resolved = os.path.join(prefix, "dosdevices", drive + ":", command[3:])
    elif not os.path.isabs(command):
        resolved = os.path.join(os.readlink(directory + "/cwd"), command)
    else:
        resolved = command
    if resolved and os.path.isfile(resolved):
        return os.path.realpath(resolved)
    return mapped_executable(directory, name)


def read_environ_var(directory, prefix):
    try:
        with open(directory + "/environ", "rb") as source:
            for entry in source.read(1024 * 1024).split(b"\0"):
                if entry.startswith(prefix):
                    return os.fsdecode(entry[len(prefix):])
    except OSError:
        return None
    return None


def read_cmdline(directory):
    try:
        with open(directory + "/cmdline", "rb") as source:
            raw = source.read(65536)
    except OSError:
        return ()
    return tuple(os.fsdecode(part) for part in raw.split(b"\0") if part)


def inspect(pid, read_extra=False):
    directory = f"/proc/{pid}"
    try:
        if os.stat(directory).st_uid != os.getuid():
            return None
        with open(directory + "/stat", "rb") as source:
            stat = source.read().rsplit(b") ", 1)[1].split()
        if stat[0] in (b"Z", b"X"):
            return None
        executable = os.readlink(directory + "/exe")
        if not os.path.isabs(executable):
            return None
        executable = wine_executable(directory, executable) or executable
        resolved_exe = os.path.realpath(executable)
        if not read_extra:
            return int(stat[19]), resolved_exe, (), None
        cmdline = read_cmdline(directory)
        appimage = read_environ_var(directory, b"APPIMAGE=")
        if appimage:
            appimage = os.path.realpath(appimage)
        return int(stat[19]), resolved_exe, cmdline, appimage
    except (OSError, ValueError, IndexError):
        return None


def inside(executable, roots):
    return any(executable.startswith(root + "/") for root in roots)


def arg_matches(cmdline, needles):
    if not needles or not cmdline:
        return False
    for arg in cmdline[1:]:
        candidates = [arg]
        if "=" in arg:
            candidates.append(arg.split("=", 1)[1])
        for candidate in candidates:
            if candidate in needles:
                return True
            if candidate.startswith("/") and os.path.exists(candidate):
                if os.path.realpath(candidate) in needles:
                    return True
    return False


def matches_target(executable, cmdline, appimage, roots, exact_paths, match_args):
    if roots and inside(executable, roots):
        return True
    if exact_paths:
        if executable in exact_paths:
            return True
        if appimage and appimage in exact_paths:
            return True
        if arg_matches(cmdline, exact_paths):
            return True
    if match_args and arg_matches(cmdline, match_args):
        return True
    return False


def compile_target(target):
    roots = tuple(
        os.path.realpath(root)
        for root in target.get("roots", ())
        if os.path.isdir(root) and os.path.realpath(root) != "/"
    )
    exact_paths = set()
    for path in target.get("exact_paths", ()):
        if path:
            exact_paths.add(path)
            if os.path.exists(path):
                exact_paths.add(os.path.realpath(path))
    match_args = set()
    for arg in target.get("match_args", ()):
        if arg:
            match_args.add(arg)
            if os.path.exists(arg):
                match_args.add(os.path.realpath(arg))
    return target["key"], roots, frozenset(exact_paths), frozenset(match_args)


def run(request):
    targets = [compile_target(target) for target in request["targets"]]
    need_extra = any(exact_paths or match_args for _, _, exact_paths, match_args in targets)
    self_pid = os.getpid()
    if "quit" in request:
        if not hasattr(os, "pidfd_open") or not hasattr(signal, "pidfd_send_signal"):
            raise RuntimeError("This host requires Linux PID descriptors to quit a game safely")
        _, roots, exact_paths, match_args = targets[0]
        for process in request["quit"]:
            pid = process["pid"]
            if pid == self_pid:
                continue
            try:
                fd = os.pidfd_open(pid)
            except ProcessLookupError:
                continue
            try:
                observed = inspect(pid, read_extra=need_extra)
                if (
                    observed
                    and observed[0] == process["started"]
                    and matches_target(observed[1], observed[2], observed[3], roots, exact_paths, match_args)
                ):
                    signal.pidfd_send_signal(fd, signal.SIGTERM)
            except ProcessLookupError:
                pass
            finally:
                os.close(fd)
        return None
    running = {}
    primary = set()
    for row in os.scandir("/proc"):
        if not row.name.isascii() or not row.name.isdecimal():
            continue
        pid_int = int(row.name)
        if pid_int == self_pid:
            continue
        observed = inspect(row.name, read_extra=need_extra)
        if observed:
            started, executable, cmdline, appimage = observed
            is_auxiliary = os.path.basename(executable).lower() in AUXILIARY_EXECUTABLES
            for key, roots, exact_paths, match_args in targets:
                if matches_target(executable, cmdline, appimage, roots, exact_paths, match_args):
                    running.setdefault(key, []).append({"pid": pid_int, "started": started})
                    if not is_auxiliary:
                        primary.add(key)
    return {
        key: sorted(processes, key=lambda process: process["pid"])
        for key, processes in running.items()
        if key in primary
    }


try:
    print(json.dumps({"data": run(json.load(sys.stdin))}))
except (OSError, RuntimeError) as error:
    print(json.dumps({"error": str(error)}))
