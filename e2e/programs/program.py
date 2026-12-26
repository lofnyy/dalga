import os
import sys
import time

import swarmpatch

frozen = getattr(sys, "frozen", False)
folder = os.path.dirname(os.path.abspath(sys.executable if frozen else __file__))


def read(name):
    with open(os.path.join(folder, name), encoding="utf-8") as f:
        return f.read().strip()


def write(s):
    with open(os.path.join(folder, "log.txt"), "a", encoding="utf-8") as f:
        f.write(s + "\n")


server, key = read("config.txt").split()
version = read("version.txt")
running = swarmpatch.start(sys.argv[1], server, key)
write(f"version {version} running {int(running)} notice {int(swarmpatch.notice() is not None)}")
end = time.time() + 40
while version == "1" and time.time() < end:
    if swarmpatch.ready() and swarmpatch.restart():
        write("restart")
        break
    time.sleep(0.1)
