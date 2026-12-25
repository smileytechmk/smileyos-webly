"""Check the picture decoder of a built Webly.app with good, unsupported and damaged pictures.

usage: python3 tools/test_pictures.py [seed] [count]
"""
from pathlib import Path
import base64, json, random, select, struct, subprocess, sys, tempfile, time, zlib
from confined import check_confined

PROGRAM = Path(__file__).resolve().parent.parent / 'dist/Webly.app/Contents/MacOS/webly-pictures'
RED, BLUE = (255, 0, 0, 255), (0, 0, 255, 255)
WEBP = base64.b64decode('UklGRiYAAABXRUJQVlA4TBkAAAAvD8ADAA8Q87//8x8OxILJ/KW7M4jof+QCAA==')


class Decoder:
    def __init__(self):
        self.p = subprocess.Popen([PROGRAM], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, bufsize=0)

    def read(self, n):
        data = b''
        while len(data) < n:
            if not select.select([self.p.stdout], [], [], 8)[0]:
                raise TimeoutError
            part = self.p.stdout.read(n - len(data))
            if not part:
                raise EOFError
            data += part
        return data

    def ask(self, body, **header):
        """None, or width, height and pixels."""
        header = json.dumps({'op': 'picture', **header}).encode()
        try:
            for part in (header, body):
                self.p.stdin.write(struct.pack('<I', len(part)) + part)
        except BrokenPipeError:
            raise EOFError
        info = json.loads(self.read(struct.unpack('<I', self.read(4))[0]))
        pixels = self.read(struct.unpack('<I', self.read(4))[0])
        if not info:
            assert not pixels
            return None
        assert 0 < info['w'] <= 1024 and 0 < info['h'] <= 1024 and len(pixels) == info['w'] * info['h'] * 4, info
        return info['w'], info['h'], pixels

    def close(self):
        self.p.kill()
        self.p.wait()


def png(w, h, color, claim=None):
    def chunk(tag, body):
        return struct.pack('>I', len(body)) + tag + body + struct.pack('>I', zlib.crc32(tag + body))
    rows = b''.join(b'\0' + b''.join(bytes(color(x, y)) for x in range(w)) for y in range(h))
    size = struct.pack('>IIBBBBB', *(claim or (w, h)), 8, 6, 0, 0, 0)
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', size) + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b'')


def halves(x, y):
    return RED if x < 8 else BLUE


def near(pixels, at, color, slack):
    return all(abs(a - b) <= slack for a, b in zip(pixels[at * 4:at * 4 + 4], color))


def main():
    seed, count = (int(sys.argv[i]) if len(sys.argv) > i else n for i, n in ((1, 1), (2, 400)))
    square = png(16, 16, halves)
    samples = {'png': square, 'webp': WEBP, 'ico': struct.pack('<HHHBBBBHHII', 0, 1, 1, 16, 16, 0, 0, 1, 32, len(square), 22) + square}
    with tempfile.TemporaryDirectory() as d:
        source = Path(d) / 'source.png'
        source.write_bytes(square)
        for kind in ('jpeg', 'gif', 'bmp', 'tiff', 'heic'):
            out = Path(d) / kind
            subprocess.run(['sips', '-s', 'format', kind, source, '--out', out], check=True, capture_output=True)
            samples[kind] = out.read_bytes()
    decoder = Decoder()
    unsupported = {kind: samples.pop(kind) for kind in ('tiff', 'heic')}
    for kind, data in samples.items():
        found = decoder.ask(data)
        assert found and found[:2] == (16, 16), (kind, found and found[:2])
        # Colour management may move a saturated colour a little.
        assert near(found[2], 17, RED, 24) and near(found[2], 30, BLUE, 24), (kind, *found[2][68:72], *found[2][120:124])
    assert decoder.ask(square)[2][68:72] == bytes(RED), 'exact colours'
    clear = decoder.ask(png(4, 4, lambda x, y: (200, 100, 40, 128)))[2]
    assert near(clear, 5, (200, 100, 40, 128), 2), tuple(clear[20:24])
    assert decoder.ask(png(1500, 30, lambda x, y: RED))[:2] == (1024, 20), 'made smaller'
    print(f'{", ".join(samples)}: size, colour and transparency passed')

    for kind, data in unsupported.items():
        assert decoder.ask(data) is None, kind
    svg = b"<svg viewBox='0 0 20 20'><circle cx='10' cy='10' r='9' fill='#0000ff'/></svg>"
    for data in (b'', b'not a picture', square[:40], svg, b'%PDF-1.4', png(1, 1, halves, claim=(60000, 60000))):
        assert decoder.ask(data) is None, data[:20]
    prefix = b'data:image/svg+xml;utf8,'
    icon = decoder.ask(prefix + svg.replace(b'#', b'%23'), op='icon', w=20, h=20)
    assert icon and near(icon[2], icon[0] * (icon[1] // 2) + icon[0] // 2, BLUE, 24), icon and icon[:2]
    for shape in (b"<image href='file:///etc/hosts'/>", b"<path fill='url(x)'/>", b'<script/>'):
        assert decoder.ask(prefix + b"<svg viewBox='0 0 9 9'>" + shape + b'</svg>', op='icon', w=20, h=20) is None
    assert decoder.ask(square), 'still working'
    check_confined(decoder.p.pid, font=False)
    print('Unsupported, oversized and unsafe pictures refused')

    # Damaged files. Apple's decoder may stop, which costs one picture. It must not hang.
    rng, stopped, shown = random.Random(seed), 0, 0
    pool = list(samples.values()) + list(unsupported.values())
    slowest = 0
    for _ in range(count):
        data = bytearray(rng.choice(pool))
        for _ in range(rng.randint(1, 12)):
            data[rng.randrange(len(data))] = rng.randrange(256)
        if rng.random() < .3:
            del data[rng.randrange(len(data)):]
        start = time.monotonic()
        try:
            shown += decoder.ask(bytes(data)) is not None
        except EOFError:
            stopped += 1
            decoder.close()
            decoder = Decoder()
        slowest = max(slowest, time.monotonic() - start)
    assert decoder.ask(square)[2][68:72] == bytes(RED), 'still right afterwards'
    decoder.p.stdin.close()
    assert decoder.p.wait(timeout=5) == 0, 'ends with the app'
    print(f'seed {seed}: {count} damaged pictures, {shown} shown, {stopped} stopped the decoder, slowest {slowest:.2f} s')


if __name__ == '__main__':
    main()
