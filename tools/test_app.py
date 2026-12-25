"""Drive the Mac app against an HTTPS server on this computer. Opens a Webly window for a few seconds.

usage: python3 tools/test_app.py [--no-build]
Builds a separate app in target/local-test which trusts this server. The normal app never does.
"""
from collections import Counter
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from confined import check_confined
import os, ssl, struct, subprocess, sys, tempfile, threading, time, zlib

ROOT = Path(__file__).resolve().parent.parent
APP = ROOT / 'target/local-test/Webly.app/Contents/MacOS/Webly'
lock = threading.Lock()
hits, active, peak, port = Counter(), 0, 0, 0
headers = {}
forms = []


def png(w, h, rgb):
    def chunk(tag, body):
        return struct.pack('>I', len(body)) + tag + body + struct.pack('>I', zlib.crc32(tag + body))
    rows = (b'\0' + bytes(rgb) * w) * h
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b''))


def page(title, body, head=''):
    return 'text/html', f'<!doctype html><title>{title}</title>{head}<body>{body}'.encode()


def respond(path):
    """(type, body, seconds to wait, cache header)"""
    if path in ('/loading', '/loading?slow'):
        head = ''.join(f'<link rel=stylesheet href=/s{i}.css>' for i in range(3))
        images = ''.join(f'<img src=/i{i}.png width=40 height=40>' for i in range(12))
        return *page('Loading', f'<div style="height:40px"></div><div>{images}</div>', head), 0, 'max-age=600'
    if path == '/broken':
        # This build stops the decoder at a picture that says "stop".
        images = ''.join(f'<img src=/{n}.png width=40 height=40>' for n in ('stop1', 'ib1', 'junk', 'ib2', 'stop2', 'ib3'))
        return *page('Broken', f'<style>body{{margin:0}}img{{display:block}}</style>{images}'), 0, 'no-store'
    if path.startswith('/stop'):
        return 'image/png', b'stop', 0, 'no-store'
    if path == '/junk.png':
        return 'image/png', png(40, 40, (1, 2, 3))[:60], 0, 'no-store'
    if path == '/plain':
        return *page('Plain', '<p>Plain page</p>'), 0, 'max-age=600'
    if path == '/long':
        return *page('Long', '<p>Top</p><div style="height:4000px"></div><p>End</p>'), 0, 'max-age=600'
    if path == '/cdn':
        # localhost and 127.0.0.1 are different hosts to the browser
        cdn = f'https://127.0.0.1:{port}'
        return *page('CDN', f'<div style="height:40px"></div><img src={cdn}/icdn.png width=40 height=40>'
                     f'<img src={cdn}/beacon.png width=1 height=1><img src=https://www.google-analytics.com/a.png>'
                     f'<img src={cdn}/away.png width=30 height=30>',
                     f'<link rel=stylesheet href={cdn}/cdn.css>'), 0, 'no-store'
    if path == '/cdn.css':
        return 'text/css', b'body{margin:0;background:rgb(4,90,60)}', 0, 'no-store'
    if path.startswith('/form'):
        method, action = ('get', '/found') if path.endswith('get') else ('post', '/moved' if path.endswith('redirect') else '/answer')
        return *page('Form', f'<form method={method} action={action}><input name=who value=Ana><textarea name=note></textarea>'
                     '<select name=size><option value=s>Small<option value=l>Large</select><button name=go value=1>Send</button></form>',
                     '<style>body{margin:0}input,select,textarea,button{display:block;box-sizing:border-box;margin:0;width:200px;height:30px}'
                     'textarea{height:90px}</style>'), 0, 'no-store'
    if path.startswith('/found?'):
        return *page('Found', '<p>x</p>'), 0, 'no-store'
    if path == '/crash':
        return *page('Crash', '<p>x</p>'), 0, 'no-store'
    if path.startswith('/s') and path.endswith('.css'):
        i = int(path[2:-4])
        # The first sheet is the slowest: arrival order must not decide the cascade.
        return 'text/css', f'body{{margin:0;background:rgb(1,2,{[90, 150, 200][i]})}}'.encode(), [.3, .2, .1][i], 'max-age=600'
    if path.startswith('/i') and path.endswith('.png'):
        return 'image/png', png(40, 40, (250, 10, 20)), .2, 'no-store' if path == '/i11.png' else 'max-age=600'


class Handler(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'

    def do_GET(self):
        global active, peak
        with lock:
            headers[self.path] = (self.headers['Host'], dict(self.headers))
            hits[self.path] += 1
            active += 1
            peak = max(peak, active)
        try:
            if self.path == '/away.png':
                self.send_response(302)
                self.send_header('Location', f'https://localhost:{port}/tracked.png')
                self.send_header('Content-Length', '0')
                self.end_headers()
                return
            found = respond(self.path)
            kind, body, wait, cache = found or ('text/plain', b'', 0, 'no-store')
            time.sleep(wait)
            self.send_response(200 if found else 404)
            self.send_header('Content-Type', kind)
            self.send_header('Content-Length', str(len(body)))
            self.send_header('Cache-Control', cache)
            self.end_headers()
            self.wfile.write(body)
        finally:
            with lock:
                active -= 1

    def do_POST(self):
        body = self.rfile.read(int(self.headers['Content-Length'])).decode()
        with lock:
            forms.append((self.path, body, dict(self.headers)))
        moved = self.path == '/moved'
        kind, answer = page('Answer', '<p>Thank you</p>')
        time.sleep(.2)
        self.send_response(303 if moved else 200)
        if moved:
            self.send_header('Location', '/plain')
            answer = b''
        self.send_header('Content-Type', kind)
        self.send_header('Content-Length', str(len(answer)))
        self.end_headers()
        self.wfile.write(answer)

    def log_message(self, *args):
        pass


class Server(ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, address):
        pass  # the app may drop a connection when it leaves a page


def main():
    global port
    if '--no-build' not in sys.argv:
        subprocess.run(['bash', ROOT / 'apps/macos/build.sh'], check=True, env={**os.environ, 'WEBLY_LOCAL_TEST': '1'},
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    with tempfile.TemporaryDirectory() as d:
        subprocess.run(['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=localhost',
                        '-addext', 'subjectAltName=DNS:localhost,IP:127.0.0.1', '-keyout', f'{d}/key', '-out', f'{d}/cert'],
                       check=True, capture_output=True)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(f'{d}/cert', f'{d}/key')
    server = Server(('127.0.0.1', 0), Handler)
    server.socket = context.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    port = server.server_port
    base = f'https://localhost:{server.server_port}'
    app = subprocess.Popen([APP, '--local-test', base], env={**os.environ, 'WEBLY_TEST_SECRET': 'x'})
    try:
        for _ in range(200):
            # A renderer that has painted the start page has long confined itself.
            if hits['/loading'] or app.poll() is not None:
                break
            time.sleep(.05)
        children = subprocess.run(['pgrep', '-P', str(app.pid)], capture_output=True, text=True).stdout.split()
        assert len(children) == 1, f'one renderer for one tab: {children}'
        check_confined(int(children[0]), started_by_app=True)
        code = app.wait(timeout=90)
    finally:
        app.kill()
    assert code == 0, f'the app stopped with {code}'
    # First visit and Reload reach the server. Back does not, except for what must not be stored.
    assert hits['/loading'] == 2, hits
    assert hits['/i0.png'] == hits['/s0.css'] == 2, hits
    assert 3 <= hits['/i11.png'] <= 4, hits  # the last visit may leave before it
    assert hits['/crash'] == 3, hits  # two tries, then one for Reload
    assert hits['/cdn.css'] == hits['/icdn.png'] == hits['/away.png'] == 1, hits
    assert not hits['/beacon.png'] and not hits['/tracked.png'], hits
    host, sent = headers['/icdn.png']
    assert host.startswith('127.0.0.1') and not {'Cookie', 'Referer', 'Origin'} & set(sent), sent
    assert 3 <= peak <= 6, f'{peak} requests at once'
    assert [f[0] for f in forms] == ['/answer', '/moved'], forms
    assert forms[0][1] == 'who=Ana+B%C3%A9&note=one%0D%0Atwo+%26+three&size=l&go=1', forms[0]
    sent = forms[0][2]
    assert sent['Origin'] == base and sent['Content-Type'] == 'application/x-www-form-urlencoded', sent
    assert not {'Cookie', 'Referer'} & set(sent) and not hits['/answer'], sent
    print(f'Server saw up to {peak} requests at once and no repeats on Back')


if __name__ == '__main__':
    main()
