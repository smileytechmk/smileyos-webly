#!/bin/bash
set -eu
cd "$(dirname "$0")/js"
BIN="${BIN:-../../../../target/release/examples/run}"
python3 - "$BIN" "$@" <<'PY'
from pathlib import Path
import subprocess,sys,difflib
files=sys.argv[2:] or sorted(Path().glob('*.js'))
bad=[]
for path in files:
    try:
        def run(cmd):
            args=[cmd,path] if cmd!='node' else [cmd,'-e',"require('vm').runInThisContext(require('fs').readFileSync(process.argv[1],'utf8'))",path]
            return subprocess.run(args,capture_output=True,timeout=20,check=True).stdout.splitlines(True)
        expected,actual=run('node'),run(sys.argv[1])
        if expected==actual: continue
        print(path,*list(difflib.diff_bytes(difflib.unified_diff,expected,actual))[:30])
    except subprocess.SubprocessError as error:
        print(path,error)
    bad.append(str(path))
print('pass',len(files)-len(bad),'fail',len(bad),*bad)
sys.exit(bool(bad) or not files)
PY
