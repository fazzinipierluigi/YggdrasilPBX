#!/usr/bin/env python3
"""Server HTTP di prova della rubrica (Fase 3, pezzo 6, Task 1).

Registra ogni richiesta (percorso, query, intestazioni) in JSON lines su
/tmp/http.log e risponde secondo /tmp/mode: ok (200 col nome di /tmp/name,
subito), slow:SECONDI, 403, 500, mute (accetta e non risponde mai), empty
(200 a corpo vuoto), long:N (nome di N byte), 403b/500b (stato con corpo),
drip (corpo a goccia, 4 s). Uso: httpd.py PORTA
"""
import json, sys, time, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit, parse_qs

def mode():
    try:
        return open('/tmp/mode').read().strip() or 'ok'
    except OSError:
        return 'ok'

class H(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.0'
    def log_message(self, *a):
        pass
    def do_GET(self):
        u = urlsplit(self.path)
        rec = {'t': time.time(), 'path': u.path, 'query': parse_qs(u.query),
               'raw': self.path, 'headers': {k.lower(): v for k, v in self.headers.items()},
               'hlist': [[k, v] for k, v in self.headers.items()]}
        with open('/tmp/http.log', 'a') as f:
            f.write(json.dumps(rec, ensure_ascii=False) + '\n')
        m = mode()
        if m == 'mute':
            time.sleep(60)
            return
        if m.startswith('slow:'):
            time.sleep(float(m[5:]))
        if m in ('403', '500'):
            self.send_response(int(m)); self.send_header('Content-Length', '0'); self.end_headers(); return
        if m in ('403b', '500b'):
            body = b'ERRORE-DEL-SERVER'
            self.send_response(int(m[:3])); self.send_header('Content-Length', str(len(body)))
            self.end_headers(); self.wfile.write(body); return
        if m.startswith('drip'):
            # intestazioni subito, poi 1 byte ogni 0,4 s per 10 byte (4 s in tutto)
            self.send_response(200); self.send_header('Content-Length', '10'); self.end_headers()
            for _ in range(10):
                self.wfile.write(b'x'); self.wfile.flush(); time.sleep(0.4)
            return
        if m == 'empty':
            body = b''
        elif m.startswith('long:'):
            body = ('N' * int(m[5:])).encode()
        else:
            try:
                body = open('/tmp/name', 'rb').read().rstrip(b'\n')
            except OSError:
                body = 'Rossi Mario'.encode()
        self.send_response(200)
        self.send_header('Content-Type', 'text/plain; charset=utf-8')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

ThreadingHTTPServer(('127.0.0.1', int(sys.argv[1])), H).serve_forever()
