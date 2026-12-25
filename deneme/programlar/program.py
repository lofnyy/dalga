import os
import sys
import time

import dalga

donmus = getattr(sys, "frozen", False)
klasor = os.path.dirname(os.path.abspath(sys.executable if donmus else __file__))


def oku(ad):
    with open(os.path.join(klasor, ad), encoding="utf-8") as f:
        return f.read().strip()


def yaz(s):
    with open(os.path.join(klasor, "log.txt"), "a", encoding="utf-8") as f:
        f.write(s + "\n")


adres, anahtar = oku("ayar.txt").split()
surum = oku("surum.txt")
acik = dalga.baslat(sys.argv[1], adres, anahtar)
yaz(f"surum {surum} calisiyor {int(acik)} bildirim {int(dalga.bildirim() is not None)}")
son = time.time() + 40
while surum == "1" and time.time() < son:
    if dalga.hazir() and dalga.yeniden_baslat():
        yaz("yeniden baslat")
        break
    time.sleep(0.1)
