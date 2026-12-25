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


KEYS = ['left', 'right', 'up', 'down', 'wordLeft', 'wordRight', 'start', 'end', 'top', 'bottom', 'selectAll', 'deleteBack',
        'deleteForward', 'deleteWordBack', 'deleteToStart', 'enter', 'tab', 'backtab', 'mark', 'insert', 'insert', 'insert']


def typing(r):
    """A form, and keys, text and clicks in random order."""
    limit = r.choice(['', f'maxlength={r.randrange(12)}'])
    text = ''.join(r.choices(PIECES[-9:], k=30))
    form = (f'<form method=post><input name=a {limit} value="{text}"><textarea name=b style="width:{r.randrange(200)}px">{text}\n{text}'
            '</textarea><select><option>1<option>2</select><input type=reset><button>x</button></form>')
    out = [(dict(op='load', url='https://example.org/'), form.encode())]
    for _ in range(80):
        if r.random() < .12:
            out.append((dict(op='click', x=r.randrange(400), y=r.randrange(120)), b''))
        else:
            q = dict(op='edit', action=r.choice(KEYS), extend=r.random() < .3)
            if r.random() < .1:
                q['replace'] = [r.randrange(90), r.randrange(9)]
            out.append((q, ''.join(r.choices(PIECES[-12:] + ['👩\u200d👧', '🇲🇰', '\r\n'], k=r.randrange(9))).encode()))
    return out


def load(body):
    return run([(dict(op='load', url='https://example.org/'), body)])


def run(commands):
    data = b''.join(struct.pack('<I', len(b)) + b for q, body in commands
                    for b in (json.dumps(dict(w=800, h=600) | q).encode(), body))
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
    for i in range(count // 10):
        error = run(typing(r))
        if error:
            bad += 1
            print(f'seed {seed} typing {i} {error}')
    print(f'seed {seed}: {count} documents and {count // 10} typing sessions, {bad} failed')
    sys.exit(bool(bad) or not count)


if __name__ == '__main__':
    main()
