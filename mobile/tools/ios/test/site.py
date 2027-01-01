"""site.py FOLDER CERTIFICATE: a small web site for run.sh. Prints its addresses, http and https.

/file/NAME files from FOLDER, /page a page with a video, /missing 404, /silent never answers,
/slow sends a video very slowly, /busy only answers the first time, /gzip a compressed page.
Against the app: /greedy a page that some searches need hours for, /endless a page without an end,
/away sends to /page and then doesn't stop talking,
/bomb a small page that unpacks into a gigabyte, /huge.m3u8 a video in one piece of 400 MB.
"""
import gzip
import http.server
import os
import ssl
import sys
import threading
import time
import zlib

folder = sys.argv[1]
asked = set()
PAGE = b'''<html><head><title>A test page</title></head><body>
<video poster="/file/one.jpg"><source src="/file/merged.mp4" type="video/mp4"></video></body></html>'''
GREEDY = b'<html><head><title>x</title>' + b'<meta ' * 200000
ZEROS = b'\0' * (1 << 20)


def bomb():
    pack = zlib.compressobj(9, zlib.DEFLATED, 31)
    return pack.compress(PAGE) + b''.join(pack.compress(ZEROS) for _ in range(1024)) + pack.flush()


class Site(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'

    def log_message(self, *_):
        pass

    def answer(self, data, kind, *headers, code=200):
        self.send_response(code)
        self.send_header('Content-Type', kind)
        self.send_header('Content-Length', str(len(data)))
        for header in headers:
            self.send_header(*header)
        self.end_headers()
        if self.command != 'HEAD':
            self.wfile.write(data)

    def do_GET(self):
        path = self.path.split('?')[0]
        if path.startswith('/file/'):
            name = os.path.join(folder, os.path.basename(path))
            if not os.path.isfile(name):
                return self.answer(b'no', 'text/plain', code=404)
            with open(name, 'rb') as f:
                data = f.read()
            kind = {'.mp4': 'video/mp4', '.m3u8': 'application/vnd.apple.mpegurl', '.ts': 'video/mp2t',
                    '.webm': 'video/webm', '.vtt': 'text/vtt'}.get(os.path.splitext(name)[1], 'image/jpeg')
            span = self.headers.get('Range', '')
            if span.startswith('bytes=') and span[6:].split('-')[0]:
                first, _, last = span[6:].partition('-')
                first, last = int(first), min(int(last or len(data)), len(data) - 1)
                return self.answer(data[first:last + 1], kind,
                                   ('Content-Range', f'bytes {first}-{last}/{len(data)}'), code=206)
            return self.answer(data, kind, ('Accept-Ranges', 'bytes'))
        if path == '/page':
            return self.answer(PAGE, 'text/html')
        if path == '/gzip':
            return self.answer(gzip.compress(PAGE), 'text/html', ('Content-Encoding', 'gzip'))
        if path == '/greedy':
            return self.answer(GREEDY, 'text/html')
        if path == '/bomb':
            return self.answer(bomb(), 'text/html', ('Content-Encoding', 'gzip'))
        if path in ('/endless', '/away'):
            self.send_response(200 if path == '/endless' else 302)
            self.send_header('Content-Type', 'text/html')
            self.send_header('Location', '/page')
            self.end_headers()
            self.close_connection = True
            self.wfile.write(PAGE)
            while self.command != 'HEAD':
                self.wfile.write(ZEROS)
            return None
        if path == '/huge.m3u8':
            return self.answer(b'#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6,\nhuge.ts\n#EXT-X-ENDLIST\n',
                               'application/vnd.apple.mpegurl')
        if path == '/huge.ts':
            self.send_response(200)
            self.send_header('Content-Type', 'video/mp2t')
            self.send_header('Content-Length', str(400 << 20))
            self.end_headers()
            if self.command != 'HEAD':
                for _ in range(400):
                    self.wfile.write(ZEROS)
            return None
        if path == '/busy':
            code = 503 if self.path in asked else 200
            asked.add(self.path)
            return self.answer(b'\0' * 5000, 'video/mp4', code=code)
        if path == '/silent':
            time.sleep(60)
            return None
        if path == '/slow':
            self.send_response(200)
            self.send_header('Content-Type', 'video/mp4')
            self.send_header('Content-Length', '100000000')
            self.end_headers()
            if self.command != 'HEAD':
                for _ in range(600):
                    self.wfile.write(b'\0' * 20000)
                    time.sleep(0.1)
            return None
        return self.answer(b'nothing here', 'text/plain', code=404)

    do_HEAD = do_GET

    def handle(self):
        try:
            super().handle()
        except OSError:
            pass


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, *_):
        pass


plain, secure = Server(('127.0.0.1', 0), Site), Server(('127.0.0.1', 0), Site)
tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
tls.load_cert_chain(sys.argv[2])
secure.socket = tls.wrap_socket(secure.socket, server_side=True, do_handshake_on_connect=False)
for server in plain, secure:
    threading.Thread(target=server.serve_forever, daemon=True).start()
print(f'http://127.0.0.1:{plain.server_port} https://127.0.0.1:{secure.server_port}', flush=True)
sys.stdin.read()
