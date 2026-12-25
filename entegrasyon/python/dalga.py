"""Dalga: programınızın içine gömülen güncelleyici.

Bu dosyayı ve dalga.dll'i (Linux: libdalga.so, macOS: libdalga.dylib) programınızın yanına
koyun. Kullanıcının başka bir şey yüklemesi gerekmez.

    import dalga
    dalga.baslat("programim", "https://guncelle.ornek.com", "ACIK_ANAHTAR")
    metin = dalga.bildirim()       # bir kez dolu döner; kullanıcıya gösterin
    dalga.paylasim(False)          # ayarlardaki paylaşım düğmesi
    dalga.durum()                  # {"durum": "iniyor", "inen": .., "toplam": .., ...}
    if dalga.hazir() and dalga.yeniden_baslat():
        sys.exit()                 # kapanınca kurulur ve program yeniden açılır

PyInstaller: pyinstaller --add-binary "dalga.dll;." program.py
"""
import atexit
import ctypes
import json
import os
import subprocess
import sys

_AD = {"win32": "dalga.dll", "darwin": "libdalga.dylib"}.get(sys.platform, "libdalga.so")
_k = None


def _program_klasoru():
    if getattr(sys, "frozen", False):  # PyInstaller, Nuitka vb. ile yapılmış program
        return os.path.dirname(os.path.abspath(sys.executable))
    return os.path.dirname(os.path.abspath(sys.argv[0] or "."))


def _yukle():
    for klasor in (getattr(sys, "_MEIPASS", None), os.path.dirname(os.path.abspath(__file__)), _program_klasoru()):
        yol = klasor and os.path.join(klasor, _AD)
        if yol and os.path.exists(yol):
            k = ctypes.CDLL(yol)
            k.dalga_baslat.argtypes = [ctypes.c_char_p] * 4
            k.dalga_yeniden_acma_komutu.argtypes = [ctypes.c_char_p] * 2
            k.dalga_durum.restype = k.dalga_bildirim.restype = ctypes.c_char_p
            return k
    return None


def baslat(uygulama, sunucu, anahtar, klasor=None):
    """Programın en başında çağırın. Kurulmayı bekleyen sürüm varsa kurar ve programı yeniden açar."""
    global _k
    _k = _k or _yukle()
    if _k is None:
        return False
    if not getattr(sys, "frozen", False):
        komut = subprocess.list2cmdline([sys.executable, *sys.orig_argv[1:]])
        _k.dalga_yeniden_acma_komutu(os.fsencode(sys.executable), komut.encode())
    klasor = os.fsencode(os.path.abspath(klasor or _program_klasoru()))
    if not _k.dalga_baslat(uygulama.encode(), sunucu.encode(), anahtar.encode(), klasor):
        return False
    atexit.register(kapat)
    return True


def durum():
    if _k is None:
        return {"durum": "kapali", "hata": f"{_AD} bulunamadı", "inen": 0, "toplam": 0}
    return json.loads(_k.dalga_durum())


def bildirim():
    """Kullanıcıya göstermeniz gereken paylaşım bilgisi; her kurulumda bir kez dolu, sonra None."""
    metin = _k and _k.dalga_bildirim()
    return metin.decode() if metin else None


def paylasim(acik):
    if _k:
        _k.dalga_paylasim(int(bool(acik)))


def yukleme_siniri(kib):
    """KiB/sn; 0 sınırsız."""
    if _k:
        _k.dalga_yukleme_siniri(int(kib))


def hazir():
    return bool(_k and _k.dalga_hazir())


def yeniden_baslat():
    """True dönerse programı kapatın; güncelleme kurulur ve program yeniden açılır."""
    return bool(_k and _k.dalga_yeniden_baslat())


def kapat():
    """Program kapanırken kendiliğinden çağrılır."""
    if _k:
        for akis in (sys.stdout, sys.stderr):
            try:
                akis.flush()
            except (AttributeError, OSError, ValueError):
                pass  # pencereli programlarda bunlar yoktur
        _k.dalga_kapat()
