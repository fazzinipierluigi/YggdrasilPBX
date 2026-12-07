#!/usr/bin/env python3
"""Manda un SUBSCRIBE ua-profile (stile Yealink, scritto a mano) a DEST:5060
(unicast o 224.0.1.75) dall'IP locale e stampa ogni risposta con il tempo.
sub.py IP_LOCALE DEST [secondi]"""
import socket, sys, time
local, dest = sys.argv[1], sys.argv[2]
wait = float(sys.argv[3]) if len(sys.argv) > 3 else 3
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
s.bind((local, 0)); port = s.getsockname()[1]
if dest.startswith("224."):
    s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_IF, socket.inet_aton(local))
    s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_TTL, 1)
mac = "001565aabbcc"
msg = (f"SUBSCRIBE sip:MAC%3a{mac}@{dest} SIP/2.0\r\n"
       f"Via: SIP/2.0/UDP {local}:{port};branch=z9hG4bK{int(time.time())}\r\n"
       f"From: <sip:MAC%3a{mac}@{dest}>;tag=abc123\r\nTo: <sip:MAC%3a{mac}@{dest}>\r\n"
       f"Call-ID: spike-{int(time.time())}@{local}\r\nCSeq: 1 SUBSCRIBE\r\n"
       f"Contact: <sip:MAC%3a{mac}@{local}:{port}>\r\nMax-Forwards: 70\r\n"
       f"User-Agent: Yealink SIP-T46G 28.81.0.30\r\nExpires: 0\r\n"
       f"Event: ua-profile;profile-type=\"device\";vendor=\"Yealink\";model=\"SIP-T46G\";version=\"28.81.0.30\"\r\n"
       f"Accept: application/url\r\nContent-Length: 0\r\n\r\n")
t0 = time.time()
s.sendto(msg.encode(), (dest, 5060))
s.settimeout(0.2)
while time.time() - t0 < wait:
    try:
        d, p = s.recvfrom(4096)
        print(f"[{time.time()-t0:.3f}s da {p[0]}:{p[1]}] {d.decode(errors='replace').splitlines()[0]}")
        print("   " + "\n   ".join(d.decode(errors='replace').splitlines()[1:8]))
    except socket.timeout:
        pass
print("fine attesa")
