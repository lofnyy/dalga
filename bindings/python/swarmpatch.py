"""SwarmPatch: an updater that you embed in your program.

Put this file and swarmpatch.dll (Linux: libswarmpatch.so, macOS: libswarmpatch.dylib) next to
your program. Your users don't need to install anything else.

    import swarmpatch
    swarmpatch.start("my-app", "https://updates.example.com", "PUBLIC_KEY")
    text = swarmpatch.notice()          # returned once; show it to the user
    swarmpatch.set_sharing(False)       # the sharing switch in your settings
    swarmpatch.status()                 # {"state": "downloading", "downloaded": .., "total": .., ...}
    if swarmpatch.ready() and swarmpatch.restart():
        sys.exit()                      # is updated and reopened once it has closed

PyInstaller: pyinstaller --add-binary "swarmpatch.dll;." program.py
"""
import atexit
import ctypes
import json
import os
import subprocess
import sys

_NAME = {"win32": "swarmpatch.dll", "darwin": "libswarmpatch.dylib"}.get(sys.platform, "libswarmpatch.so")
_lib = None


def _program_dir():
    if getattr(sys, "frozen", False):  # built with PyInstaller, Nuitka or similar
        return os.path.dirname(os.path.abspath(sys.executable))
    return os.path.dirname(os.path.abspath(sys.argv[0] or "."))


def _load():
    for folder in (getattr(sys, "_MEIPASS", None), os.path.dirname(os.path.abspath(__file__)), _program_dir()):
        path = folder and os.path.join(folder, _NAME)
        if path and os.path.exists(path):
            lib = ctypes.CDLL(path)
            lib.swarmpatch_start.argtypes = [ctypes.c_char_p] * 4
            lib.swarmpatch_set_restart_command.argtypes = [ctypes.c_char_p] * 2
            lib.swarmpatch_status.restype = lib.swarmpatch_notice.restype = ctypes.c_char_p
            return lib
    return None


def start(app, server, public_key, folder=None):
    """Call this first. If a version is waiting to be installed, installs it and reopens the program."""
    global _lib
    _lib = _lib or _load()
    if _lib is None:
        return False
    if not getattr(sys, "frozen", False):
        command = subprocess.list2cmdline([sys.executable, *sys.orig_argv[1:]])
        _lib.swarmpatch_set_restart_command(os.fsencode(sys.executable), command.encode())
    folder = os.fsencode(os.path.abspath(folder or _program_dir()))
    if not _lib.swarmpatch_start(app.encode(), server.encode(), public_key.encode(), folder):
        return False
    atexit.register(stop)
    return True


def status():
    if _lib is None:
        return {"state": "off", "error": f"{_NAME} not found", "downloaded": 0, "total": 0}
    return json.loads(_lib.swarmpatch_status())


def notice():
    """The sharing notice, which you have to show to the user; returned once per installation, then None."""
    text = _lib and _lib.swarmpatch_notice()
    return text.decode() if text else None


def set_sharing(on):
    """Turning sharing off stops uploads immediately; updates still arrive."""
    if _lib:
        _lib.swarmpatch_set_sharing(int(bool(on)))


def set_upload_limit(kib):
    """KiB/s; 0 means no limit."""
    if _lib:
        _lib.swarmpatch_set_upload_limit(int(kib))


def ready():
    return bool(_lib and _lib.swarmpatch_ready())


def restart():
    """If this returns True, close the program; it is updated and reopened."""
    return bool(_lib and _lib.swarmpatch_restart())


def stop():
    """Called automatically when the program closes."""
    if _lib:
        for stream in (sys.stdout, sys.stderr):
            try:
                stream.flush()
            except (AttributeError, OSError, ValueError):
                pass  # programs without a console don't have these
        _lib.swarmpatch_stop()
