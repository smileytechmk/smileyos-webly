"""Load hostile documents in the release renderer and report crashes or hangs.

usage: python3 tools/fuzz_worker.py [seed] [count]
The same seed and count always produce the same documents.
"""
from pathlib import Path
import json, random, struct, subprocess, sys

BIN = Path(__file__).resolve().parent.parent / 'target/release/webly-worker'
PIECES = ['<', '>', '</', '<!', '<!--', '-->', '<!doctype', '<![CDATA[', ']]>', '<?', '/', '&', '&#', '&#x',
          '=', '"', "'", '<a href="', '<b', '<svg>', '<style>', '</style>', '<table>', '<td>', '<p style="',
          '<input ', '<img src=x ', '<script>', '<template>', 'width:', 'calc(', 'url(', '@media', '1e9', '%',
          '(', ')', '{', '}', ':', ';', ' ', '\n', '\0', 'x', '\u0301', 'é', 'İ', 'ß', 'Привет', '日', '😀', '\ufffd']


def document(r, kind):
    if kind == 0:
        return r.randbytes(r.choice([50, 200, 3000, 20000]))
    if kind == 1:
        return ''.join(r.choices(PIECES, k=r.choice([4, 30, 300, 3000]))).encode()
    return ('<style>' + ''.join(r.choices(PIECES, k=400)) + '</style><p>x</p>').encode()


def load(body):
    head = json.dumps(dict(op='load', url='https://example.org/', w=800, h=600)).encode()
    data = b''.join(struct.pack('<I', len(b)) + b for b in (head, body))
    try:
        p = subprocess.run([BIN], input=data, capture_output=True, timeout=15)
    except subprocess.TimeoutExpired:
        return 'timed out'
    if p.returncode:
        return f'exit {p.returncode}: ' + p.stderr.decode('utf8', 'replace').strip()[:300]


def main():
    seed = int(sys.argv[1]) if len(sys.argv) > 1 else 1
    count = int(sys.argv[2]) if len(sys.argv) > 2 else 600
    r = random.Random(seed)
    bad = 0
    for i in range(count):
        body = document(r, i % 3)
        error = load(body)
        if error:
            bad += 1
            print(f'seed {seed} document {i} ({len(body)} bytes) {error}\n  {body[:120]!r}')
    print(f'seed {seed}: {count} documents, {bad} failed')
    sys.exit(bool(bad) or not count)


if __name__ == '__main__':
    main()
