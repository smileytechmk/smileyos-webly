"""Offline regression checks for an untrusted document and a trusted start page."""
from pathlib import Path
import subprocess,struct,json,sys
from confined import check_confined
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
    assert info['title']=='Static'
    assert [x['url'] for x in info['resources']]==['https://example.org/css/main.css','https://example.org/icon.png']
    cmd('css',b'body{background:#124951}',url=info['resources'][0]['url'])
    assert cmd('draw')[1]!=first
    assert cmd('find',url='unique')[0]['count']==1
    assert cmd('scroll',by=150)[0]['scroll']==150
    assert cmd('load',html,url='https://example.org/',scroll=150)[0]['scroll']==150
    assert cmd('load',url=home)[0]['scroll']==0
    # Resource collection must use the same URL as responsive layout.
    adaptive = b"""<picture><source media="(max-width:800px)" srcset="near.jpg, retina.jpg 2x">
        <img src="far.jpg" width="80" height="70"></picture>
        <img data-src="lazy.png"><img src="near.jpg">
        <img srcset="small.jpg 1x, large.jpg 2x" src="fallback.jpg">"""
    info,before=cmd('load',adaptive,url='https://example.org/')
    assert [x['url'].split('/')[-1] for x in info['resources']]==['near.jpg','lazy.png','small.jpg']
    cmd('image',bytes([255,0,0,255])*720*540,url='https://example.org/near.jpg')
    after=cmd('draw')[1]
    assert before!=after and after.count(bytes([0,0,255]))>3000
    widget=b"""<uhf-header><uhf-brand><a href="/" aria-label="Company"><img alt="Company"></a></uhf-brand><uhf-contextual-nav><a href="/main">Main</a></uhf-contextual-nav>
        <uhf-actions><a href="/extra">Dropdown</a></uhf-actions></uhf-header>
        <main><a href="/article">Article</a>
        <dynamic-price><span class="ellipsis-loading">$ ...</span></dynamic-price></main>"""
    info,_=cmd('load',widget,url='https://example.org/')
    assert {r[4] for r in info['hits'] if r[4]}=={'https://example.org/','https://example.org/main','https://example.org/article'}
    assert cmd("find",url="Live pricing",index=0)[0]["count"]==1
    vector=b'<svg width="50" height="48" viewBox="0 0 50 48"><circle cx="10" cy="10" r="8"/></svg>'
    info,_=cmd('load',vector*15,url='https://example.org/')
    assert info['resources']==[]
    info,_=cmd('draw',icons=True)
    assert len(info['icons'])==1 and info['icons'][0][0].startswith('data:image/svg+xml;utf8,<svg')
    print("Responsive image lookup and paint, static navigation and inline icon discovery passed")
    results = b'<div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.org%2F%3Fa%3D1%26b%3D2">Read</a></div>'
    data,_ = cmd('load',results,url='https://html.duckduckgo.com/html/?kp=1&q=read')
    x,y,w,h,link = data['hits'][0]
    assert link=='https://example.org/?a=1&b=2'
    assert cmd('click',x=x+w//2,y=y+h//2)[0]['next']==link
    wiki=b'<div style="height:880px">Contents</div><h1 id="firstHeading">Article</h1><div style="height:1050px"></div>'
    assert cmd('load',wiki,url='https://en.wikipedia.org/wiki/Article')[0]['scroll']>800
    assert cmd('load',wiki,url='https://en.wikipedia.org/wiki/Article#')[0]['scroll']==0
    print('Direct search hits, article position and explicit anchors passed')
    print('Worker navigation, remote script exclusion, CSS, images list, find and scrolling passed')
    article = '''<!doctype html><title>Read</title>
        <style>body{max-width:380px;font:18px/1.6 Arial}</style>
        <p><a href="https://example.org/hello?x=1&amp;y=2">Open this link</a></p>
        <aside style="float:right;width:120px">Sidebar</aside>
        <p>Привет <b>свет</b> and <a href="/learn">words</a> followed by more text that wraps onto a new line.</p>
        <div style="display:none">not visible</div><p><a href="#caf%C3%A9">Jump</a></p>
        <div style="height:1200px"></div><p id="café">Landing</p><div style="height:900px"></div>'''
    address = 'https://example.org/read'
    info,_ = cmd('load',article.encode(),url=address)
    assert info['title'] == 'Read' and not info['selected']
    x,y,w,h,link = info['hits'][0]
    assert link == 'https://example.org/hello?x=1&y=2'
    def select(x0,y0,x1,y1,clicks=1):
        return cmd('select',x0=x0,y0=y0,x=x1,y=y1,clicks=clicks)[0]
    def copied():
        return cmd('copy')[1].decode()
    cy = y+h//2
    for a,b in [(x,x+w),(x+w,x)]:
        sel = select(a,cy,b,cy)
        assert sel['selected'] and sel['highlights'] == [[x,y,w,h]], sel
        assert copied() == 'Open this link'
    select(x+8,cy,x+8,cy,2)
    assert copied() == 'Open'
    select(x+8,cy,x+8,cy,3)
    assert copied() == 'Open this link'
    cmd('select',mode='clear')
    assert not copied()
    assert cmd('click',x=x+5,y=cy)[0]['next']==link
    cmd('select',mode='all')
    text=copied()
    assert 'not visible' not in text and text.count('Landing')==1
    assert 'Привет свет and words followed by more text that wraps onto a new line.' in text, text
    assert cmd('scroll',by=900)[0]['selected'] and copied()==text
    # Select a wrapped paragraph without the adjacent sidebar.
    start = next(hit for hit in info['hits'] if hit[0]==8 and hit[1]>cy)
    end = next(hit for hit in reversed(info['hits']) if hit[4] is None)
    select(start[0], start[1]+5, end[0]+end[2], end[1]+5)
    assert copied()=='Привет свет and words followed by more text that wraps onto a new line.',copied()
    select(start[0]+9,start[1]+5,start[0]+9,start[1]+5,2)
    assert copied()=='Привет'
    # Partial forward and reverse drags must return the same UTF-8 text.
    a,b=start[0]+10,start[0]+42
    select(a,start[1]+5,b,start[1]+5)
    partial=copied()
    select(b,start[1]+5,a,start[1]+5)
    assert copied()==partial and 0<len(partial)<6 and partial in 'Привет'
    select(x,cy,end[0]+end[2],end[1]+5)
    before=copied()
    cmd('css', b'p {font-size:17px}',url='https://example.org/test.css')
    assert cmd('draw')[0]['selected'] and copied()==before
    assert not cmd('scroll',by=0)[0]['highlights']
    assert cmd('scroll',by=-900)[0]['highlights']
    cmd('select',mode='all')
    cmd('scroll',by=-900)
    assert cmd('find',url='Landing',index=0)[0]['count']==1
    cmd('select',mode='all')
    assert copied()==text
    cmd('scroll',by=-10000)
    ax,ay,aw,ah,_ = next(r for r in info['hits'] if r[4] and '#' in r[4])
    jumped,_=cmd('click',x=ax+2,y=ay+ah//2)
    assert jumped['scroll']>1000 and not jumped['selected'] and not jumped['next']
    cmd('load',url=home)
    assert not copied()
    restored,_=cmd('load',article.encode(),url=address,scroll=jumped['scroll'])
    assert restored['scroll']==jumped['scroll']
    assert cmd('load', article.encode(), url=address+'#caf%C3%A9')[0]['scroll']==jumped['scroll']
    assert cmd('load', article.encode(), url=address, initialAnchor='café')[0]['scroll']==jumped['scroll']
    assert cmd('load', article.encode(), url=address+'#missing')[0]['scroll']==0
    print('Worker link hits, reverse selection, word, line, Unicode, wrap, scroll, anchor and restoration passed')
    # No scripts execute. Keep usable fallback text and links, plus named
    # placeholder cards for controls which cannot run in the static host.
    media=b'''<!doctype html><title>Unsupported</title><style>body{margin:0}</style>
    <canvas width=320 height=140><a href="/alternative">Open description</a></canvas>
    <video controls width=320 height=140></video><audio controls></audio>
    <iframe width=320 height=140 src="https://example.org/frame"></iframe>
    <object data="embed.pdf"><a href="/guide">Open guide</a></object>'''
    info,_=cmd('load',media,url=address)
    for feature in ('Canvas graphics','Video is not','Audio is not','Embedded pages'):
        assert cmd('find',url=feature)[0]['count']>=1,feature
    assert cmd('find',url='Coming soon')[0]['count']>=5
    cmd('select',mode='all')
    assert 'Open description' in copied() and 'Open guide' in copied()
    info,_=cmd('load',b'<title>Test</title><div id="app"></div><script src="/app.js"></script>',url=address)
    assert 'Interactive page' in info['title']
    assert cmd('find',url='Coming soon')[0]['count']==1
    info,_=cmd('load',b'<title>Fallback</title><body><noscript><a href="/plain">Readable version</a></noscript><script src="/app.js"></script>',url=address)
    assert info['hits'][0][4]=='https://example.org/plain',info
    for name in ('audio','video','pdf','other'):
        info,_=cmd('load',url=address,unsupported=name)
        assert cmd('find',url='Unsupported feature')[0]['count']==1
        assert cmd('find',url='Coming soon')[0]['count']==1
    print('Worker placeholders, static links and script-only fallback passed')
    cmd('load',b'<body style="margin:0"><input type="text" style="width:160px;height:36px">',url=address)
    info,_=cmd('click',x=16,y=16)
    assert info['field'] and not info.get('message'),info
    cmd('load',b'<body style="margin:0"><input type="checkbox">',url=address)
    info,_=cmd('click',x=8,y=8)
    assert not info['field'] and not info.get('message')
    # Typing, moving, choosing and sending. Fields are 30 px high, one below the other.
    form = """<body style="margin:0"><style>input,select,textarea,button{{display:block;box-sizing:border-box;margin:0;width:200px;height:30px;font:16px Arial}}
        textarea{{height:90px}}</style><form action="/send?old=1" method={}>
        <input name=who maxlength=8 value="Ana"><input name=mail required><textarea name=note></textarea>
        <select name=size><option value=s>Small<option value=m disabled>Medium<option value=l>Large</select>
        <button name=go value=1>Send</button><input type=reset><input type=hidden name=id value=7></form>"""
    def edit(action,text='',**args):
        return cmd('edit',text.encode(),action=action,**args)[0]
    def typed(y):  # everything in the field at y
        cmd('click',x=190,y=y)
        edit('selectAll')
        return cmd('copy')[1].decode()
    cmd('load',form.format('post').encode(),url=address)
    info,before=cmd('click',x=190,y=15)
    assert info['field']['selection']==[3,0],info['field']
    edit('insert',' Марија')
    assert typed(15)=='Ana Мари','maxlength'
    typed(105)
    edit('insert','x\u0065\u0301👩‍👩‍👧z')
    edit('left'); edit('deleteBack')
    assert typed(105)=='xe\u0301z','a joined emoji is one letter'
    typed(15)
    edit('insert','one two'); edit('wordLeft',extend=True)
    info=edit('insert','2')
    assert typed(15)=='one 2' and info['field']['selection']==[5,0]
    # An input method composes, then settles, then replaces the letter before the caret.
    edit('mark','n'); edit('mark','ni'); edit('insert','你')
    edit('insert','e'); edit('insert','é',replace=[1,1])
    assert typed(15)=='你é'
    # The required field stops the form and gets the keys.
    info,_=cmd('click',x=20,y=195)
    assert 'required' in info['message'] and 38<info['field']['caret'][1]+8<60,info
    info=edit('insert','a&b=c@example.org')
    info=edit('tab')
    edit('insert','first line that is long enough to wrap\r\nsecond')
    down=info['field']['caret'][1]
    assert edit('top')['field']['caret'][1]<=down
    info=edit('down'); assert info['field']['caret'][1]==down+19,(info,down)
    edit('bottom')
    assert edit('tab')['leave'] and not edit('left').get('field')
    info,_=cmd('click',x=50,y=165)
    assert info['menu']['items']==[['Small',True],['Medium',False],['Large',True]] and info['menu']['selected']==0
    cmd('choose',index=2)
    info,body=cmd('click',x=20,y=195)
    want=b'who=%E4%BD%A0%C3%A9&mail=a%26b%3Dc%40example.org&note=first+line+that+is+long+enough+to+wrap%0D%0Asecond&size=l&go=1&id=7'
    assert info['submit']=='https://example.org/send?old=1' and body==want,(info,body)
    cmd('click',x=20,y=225)
    assert typed(15)=='Ana','reset'
    # GET replaces the query. Enter presses the first submit button.
    cmd('load',form.format('get').replace(' required','').encode(),url=address)
    cmd('click',x=190,y=15)
    assert edit('enter')['next']=='https://example.org/send?who=Ana&mail=&note=&size=s&go=1&id=7'
    # What must not be sent.
    for body,word in ((b'<input name=a><input type=password name=p value=x><button formmethod=get>In</button>',b'password'),
            (b'<input type=file required><button>In</button>',b'file'),
            (b'<button formaction="http://example.org/">In</button>',b'secure'),
            (b'<button formaction="https://192.168.1.1/">In</button>',b'local network'),
            (b'<button type=button>In</button>',b'scripts')):
        cmd('load',b'<body style="margin:0"><style>input{display:none}input[type=password],input[type=file]{display:inline-block;position:absolute;top:99px}button{display:block;width:90px;height:30px}</style><form method=post>'+body,url=address)
        info,sent=cmd('click',x=20,y=15)
        assert word.decode() in info.get('message','') and 'submit' not in info and not info['next'],(word,info)
    # A password is sent, but never shown, copied, found or measured.
    login=b"""<body style="margin:0"><style>input,button{display:block;box-sizing:border-box;margin:0;border:0;padding:0;width:200px;height:30px;font:16px Arial}</style>
        <form method=post action=/in><input name=who value=ana><input type=password name=pw maxlength=20><button>In</button></form>"""
    cmd('load',login,url=address)
    info,_=cmd('click',x=16,y=45)
    assert info['field']['secret'] and 'not save' in info['message'],info
    def pixels(secret):
        cmd('load',login,url=address); cmd('click',x=16,y=45)
        info,_=cmd('edit',secret.encode(),action='insert')
        return info['field'],cmd('draw')[1]
    wide,narrow=pixels('MMM WWW'),pixels('iii.\u00e9ll')
    assert wide==narrow,'the letters must not show'
    assert pixels('iii.ll')!=narrow,'the number of dots does'
    pixels('hunter two')
    info=edit('left',extend=True); assert info['field']['selection']==[9,1]
    for keys in ('selectAll','wordLeft','up'):
        info=edit(keys,extend=True); assert info['field']['selection'][0]==0,(keys,info['field'])
        assert cmd('copy')[1]==b'',keys
        edit('bottom')
    assert edit('wordLeft')['field']['selection']==[0,0] and edit('down')['field']['selection']==[10,0]
    assert cmd('find',url='hunter',index=0)[0]['count']==0
    cmd('select',mode='all'); assert b'hunter' not in cmd('copy')[1]
    cmd('click',x=16,y=45); cmd('click',x=199,y=45)
    assert edit('right')['field']['selection']==[10,0]
    info,body=cmd('click',x=16,y=75)
    assert info['submit']=='https://example.org/in' and info['secret'] and body==b'who=ana&pw=hunter+two',(info,body)
    cmd('click',x=199,y=45)
    assert edit('enter')['submit'] and b'hunter' not in json.dumps(edit('enter')).encode()
    cmd('load',login,url=address)
    assert cmd('click',x=16,y=75)[0]['secret'] is False,'an empty password is no secret'
    info,_=cmd('load',url='https://example.org/send',unsupported='form')
    assert info['title'].startswith('Send the form again')
    print('Typing, choosing, form requests and refusals passed')
    # Styles and pictures may come from other hosts, trackers and the local network may not.
    page = b"""<link rel=stylesheet href=https://cdn.example.net/a.css><img src=https://img.example.net/b.png>
        <img src=https://www.google-analytics.com/c.png><img src=https://192.168.1.1/d.png>
        <img src=https://count.example.net/e.png width=1 height=1><img src=/pixel.png width=1 height=1>"""
    info,_=cmd('load',page,url=address)
    assert [r['url'].split('/')[-1] for r in info['resources']]==['a.css','b.png','pixel.png'],info['resources']
    info,_=cmd('load',b'<link rel=stylesheet href=z.css>'+b''.join(b'<img src=%d.png>'%i for i in range(90)),url=address)
    assert len(info['resources'])==65 and not info['resources'][0]['image']
    text='\u0417\u0434\u0440\u0430\u0432\u043e'
    info,_=cmd('load','<meta charset=windows-1251><title>{}</title>'.format(text).encode('cp1251'),url=address)
    assert info['title']==text,info['title']
    print('Resource policy and page charset passed')
    if sys.platform=='darwin': check_confined(proc.pid)
finally:
    proc.stdin.close()
    proc.wait(timeout=5)
