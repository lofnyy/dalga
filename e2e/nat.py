"""How does this machine's network translate UDP? Asks several STUN servers for our address from a single socket.

A different port for each server means that other users can't know which port to send to, so most of them can't connect
to this machine.
"""
import os
import socket
import struct
import time

SERVERS = [("stun.cloudflare.com", 3478), ("stun.l.google.com", 19302), ("stun1.l.google.com", 19302), ("stun2.l.google.com", 19302)]


def ask(sock, server):
    """Returns the address (ip, port) that `server` sees, or None if it doesn't answer."""
    for _ in range(3):
        ident = os.urandom(12)
        try:
            sock.sendto(struct.pack(">HHI", 1, 0, 0x2112A442) + ident, server)
            end = time.monotonic() + 1
            while time.monotonic() < end:
                data = sock.recv(1500)
                if data[8:20] != ident:
                    continue
                at = 20
                while at + 4 <= len(data):
                    kind, size = struct.unpack(">HH", data[at:at + 4])
                    if kind == 0x20:
                        port = struct.unpack(">H", data[at + 6:at + 8])[0] ^ 0x2112
                        ip = bytes(a ^ b for a, b in zip(data[at + 8:at + 12], b"\x21\x12\xa4\x42"))
                        return socket.inet_ntoa(ip), port
                    at += 4 + (size + 3) // 4 * 4
        except OSError:
            pass
    return None


sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
sock.bind(("", 0))
sock.settimeout(1)
answers = {}
for host, port in SERVERS:
    try:
        ip = socket.gethostbyname(host)
    except OSError:
        continue
    if ip not in answers:
        answers[ip] = ask(sock, (ip, port))
seen = [a for a in answers.values() if a]
print("local port", sock.getsockname()[1], "| ports seen from outside", [a[1] for a in seen], "| addresses", len({a[0] for a in seen}),
      "| unanswered", len(answers) - len(seen))
if len(seen) < 2:
    print("nat: unknown (no answer)")
elif len(set(seen)) == 1:
    print("nat: same port for everyone")
else:
    print("nat: a different port for each server")
