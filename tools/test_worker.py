"""Offline regression checks for an untrusted document and a trusted start page."""
from pathlib import Path
import subprocess,struct,json
proc = subprocess.Popen([Path(__file__).resolve().parent.parent/'target/release/webly-worker'], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
def read():
    n,=struct.unpack('<I',proc.stdout.read(4))
    data=proc.stdout.read(n)
    assert len(data)==n
    return data
def cmd(op,body=b'',**args):
    header=json.dumps(dict(op=op,w=720,h=540,**args)).encode()
    for b in (header,body):
        proc.stdin.write(struct.pack('<I',len(b))+b)
    proc.stdin.flush()
    return json.loads(read()),read()
try:
    home='webly://home/'
    assert cmd('resolve',url='example.org')[0]['next']=='https://example.org'
    assert cmd('resolve',url='a b')[0]['next'].endswith('a+b')
    info,pixels=cmd('load',url=home)
    assert len(pixels)==720*540*4 and info['title']=='Webly'
    html=b'''<title>Static</title><script>document.title="unsafe"</script>
        <link rel="stylesheet" href="css/main.css"><p>Unique word</p><img src="icon.png">
        <div style="height:2400px">Tall</div>'''
    info,first=cmd('load',html,url='https://example.org/')
    assert info['title']=='Static' and info['back']
    assert [x['url'] for x in info['resources']]==['https://example.org/css/main.css','https://example.org/icon.png']
    cmd('css',b'body{background:#124951}',url=info['resources'][0]['url'])
    assert cmd('draw')[1]!=first
    assert cmd('find',url='unique')[0]['count']==1
    assert cmd('scroll',by=150)[0]['scroll']==150
    assert cmd('relative',by=-1)[0]['next']==home
    assert cmd('load',url=home,by=-1)[0]['forward']
    print('Worker navigation, remote script exclusion, CSS, images list, find and scrolling passed')
finally:
    proc.stdin.close()
    proc.wait(timeout=5)
