"""Compare the pages in tests/pages with their approved pictures (Mac only: they use Arial).

usage: python3 tools/test_pages.py [--approve] [name ...]
--approve replaces the pictures. Look at them before committing. Failures are saved in target/pages.
"""
from pathlib import Path
import json, struct, subprocess, sys, zlib

ROOT = Path(__file__).resolve().parent.parent
PAGES, OUT = ROOT / 'tests/pages', ROOT / 'target/pages'
W, H, CELL = 700, 500, 10
PICTURES = {'a.png': (160, 60), 'b.png': (64, 64)}


class Worker:
    def __init__(self):
        self.p = subprocess.Popen([ROOT / 'target/release/webly-worker'], stdin=subprocess.PIPE, stdout=subprocess.PIPE)

    def read(self):
        return self.p.stdout.read(struct.unpack('<I', self.p.stdout.read(4))[0])

    def cmd(self, op, body=b'', **args):
        for part in (json.dumps({'op': op, 'w': W, 'h': H, **args}).encode(), body):
            self.p.stdin.write(struct.pack('<I', len(part)) + part)
        self.p.stdin.flush()
        return json.loads(self.read()), self.read()


def picture(name):
    w, h = PICTURES[name]
    return w, h, bytes(v for y in range(h) for x in range(w) for v in (x * 255 // w, y * 255 // h, 140, 255))


def small(pixels):
    """Half size, as rows of RGB."""
    rows = []
    for y in range(0, H, 2):
        a, b = pixels[y * W * 4:(y + 1) * W * 4], pixels[(y + 1) * W * 4:(y + 2) * W * 4]
        planes = []
        for c in (2, 1, 0):
            quads = zip(a[c::8], a[c + 4::8], b[c::8], b[c + 4::8])
            planes.append(bytes(sum(q) >> 2 for q in quads))
        rows.append(bytes(v for p in zip(*planes) for v in p))
    return rows


def write_png(path, rows):
    def chunk(tag, body):
        return struct.pack('>I', len(body)) + tag + body + struct.pack('>I', zlib.crc32(tag + body))
    path.write_bytes(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', W // 2, H // 2, 8, 2, 0, 0, 0))
                     + chunk(b'IDAT', zlib.compress(b''.join(b'\0' + r for r in rows), 9)) + chunk(b'IEND', b''))


def read_png(path):
    data = path.read_bytes()
    at = data.index(b'IDAT')
    raw = zlib.decompress(data[at + 4:at + 4 + struct.unpack('>I', data[at - 4:at])[0]])
    n = W // 2 * 3 + 1
    return [raw[i + 1:i + n] for i in range(0, len(raw), n)]


def cells(rows):
    """Average colour of each square: small font differences between systems do not matter."""
    out = []
    for y in range(0, H // 2, CELL):
        for x in range(0, W // 2 * 3, CELL * 3):
            for c in range(3):
                out.append(sum(sum(r[x + c:x + CELL * 3:3]) for r in rows[y:y + CELL]) // (CELL * CELL))
    return out


def main():
    approve = '--approve' in sys.argv
    names = [a for a in sys.argv[1:] if a != '--approve'] or sorted(p.stem for p in PAGES.glob('*.html'))
    worker, bad = Worker(), []
    for name in names:
        url = f'https://pages.example.org/{name}.html'
        info, _ = worker.cmd('load', (PAGES / f'{name}.html').read_bytes(), url=url)
        for r in info['resources']:
            file = r['url'].split('/')[-1]
            if r['image']:
                w, h, rgba = picture(file)
                worker.cmd('image', rgba, url=r['url'], w=w, h=h)
            else:
                worker.cmd('css', (PAGES / file).read_bytes(), url=r['url'])
        rows = small(worker.cmd('draw')[1])
        golden = PAGES / f'{name}.png'
        if approve:
            write_png(golden, rows)
            continue
        off = [abs(a - b) for a, b in zip(cells(rows), cells(read_png(golden)))] if golden.exists() else [255]
        if max(off) > 24:
            bad.append(name)
            OUT.mkdir(parents=True, exist_ok=True)
            write_png(OUT / f'{name}.png', rows)
            print(f'{name}: {sum(o > 24 for o in off)} of {len(off)} areas differ, see target/pages/{name}.png')
    worker.p.stdin.close()
    print(f'{len(names)} pages, {len(bad)} differ' + (', pictures replaced' if approve else ''))
    sys.exit(bool(bad) or not names)


if __name__ == '__main__':
    main()
