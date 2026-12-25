"""Ask macOS what a running renderer or picture decoder may do. Used by the other tests."""
import ctypes, os, subprocess, tempfile

NONE, PATH, SERVICE = 0, 1, 2  # kinds of argument for sandbox_check
FONT = '/System/Library/Fonts/Apple Symbols.ttf'
REFUSED = [
    ('file-read-data', PATH, '/etc/hosts'), ('file-read-data', PATH, os.path.expanduser('~')),
    ('file-read-metadata', PATH, '/Applications'),
    ('process-fork', NONE, None), ('process-exec*', PATH, '/usr/bin/true'),
    ('iokit-open*', NONE, None), ('network-outbound', NONE, None), ('network-bind', NONE, None),
    ('mach-lookup', SERVICE, 'com.apple.pasteboard.1'), ('mach-lookup', SERVICE, 'com.apple.SecurityServer'),
    ('mach-lookup', SERVICE, 'com.apple.windowserver.active'),
]


def check_confined(pid, started_by_app=False, font=True):
    check = ctypes.CDLL('/usr/lib/libSystem.B.dylib').sandbox_check
    # The argument after these is variadic. ctypes needs to know where those start.
    check.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int]

    def refused(process, operation, kind, value):
        more = [] if value is None else [ctypes.c_char_p(value.encode())]
        answer = check(process, operation.encode(), kind, *more)
        assert answer in (0, 1), f'unknown to macOS: {operation}'
        return answer == 1

    assert not check(os.getpid(), None, 0), 'run this test outside a sandbox'
    assert check(pid, None, 0) == 1, 'the process has no sandbox'
    with tempfile.NamedTemporaryFile() as file:
        name = os.path.realpath(file.name)
        rules = REFUSED + [(f'file-{what}', PATH, name) for what in ('read-data', 'write-data', 'write-unlink')]
        for rule in rules:
            assert refused(pid, *rule), f'allowed: {rule}'
            assert not refused(os.getpid(), *rule), f'refused without a sandbox too: {rule}'
    assert refused(pid, 'file-read-data', PATH, FONT) != font, 'only the renderer needs the symbol font'
    if started_by_app:
        files = subprocess.run(['lsof', '-a', '-p', str(pid), '-d', '0-9999', '-Fft'], capture_output=True, text=True).stdout
        opened = [line[1:] for line in files.splitlines() if line[0] == 'f']
        assert opened == ['0', '1', '2'], f'open files: {files}'
        shown = subprocess.run(['ps', '-Eww', '-o', 'command=', '-p', str(pid)], capture_output=True, text=True).stdout
        assert 'webly-worker' in shown and 'WEBLY_TEST_SECRET' not in shown, shown
    print(f'Process {pid} is confined: {len(rules)} kinds of access refused')
