"""A pretend Spotify, website and player, with the real one's habits, and Hum's playback tests against it."""
import base64,hashlib,json,os,random,re,shutil,socket,struct,subprocess,sys,threading,time,urllib.parse
N=os.path.dirname(os.path.abspath(__file__))+'/.run'
EXE=os.environ.get('HUM_EXE') or os.path.join(os.environ.get('CARGO_TARGET_DIR') or os.path.dirname(N)+'/../target','quick','hum.exe')
def song(i,by=None,ms=60000): return {'id':i,'title':f'Song {i}','by':by or f'Artist {hash_(i)%40}','ms':ms}
def hash_(s): return int(hashlib.md5(s.encode()).hexdigest(),16)
class Rig:
    def __init__(s,name,k):
        s.http,s.eng,s.ctl=18900+k*3,18901+k*3,18902+k*3; s.root=f'{N}/{name}'; s.name=name; s.lock=threading.RLock()
        s.cat={}; s.lists={'liked':[f'L{i}' for i in range(33)],'mine':[f'P{i}' for i in range(260)],'album':[f'A{i}' for i in range(10)],'theirs':[f'Q{i}' for i in range(50)]}
        s.top={'long_term':[f'T{i}' for i in range(1200)],'medium_term':[f'M{i}' for i in range(300)],'short_term':[f'R{i}' for i in range(150)]}
        s.ws=None; s.log=[]; s.asked=[]; s.forget=False; s.stale=False; s.offline=False; s.starts=0; s.wanted=set(); s.noscope=False; s.words=True; s.newest='v1.0.0'; s.sung=None; s.made=[]; s.saved=[]; s.reset()
        threading.Thread(target=s.serve_http,daemon=True).start(); threading.Thread(target=s.serve_ws,daemon=True).start(); threading.Thread(target=s.clock,daemon=True).start()
    def reset(s): s.ctx=[]; s.ctxuri=''; s.i=0; s.q=[]; s.guest=False; s.cur=None; s.status='idle'; s.p=0.0; s.t=time.time(); s.shuffle=False; s.rep='off'; s.up=False
    def S(s,i): return s.cat.setdefault(i,song(i, 'Album Band' if i[0]=='A' else None, 3600000 if i[0]=='E' else 60000))
    # -- website
    def serve_http(s):
        l=socket.socket(); l.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1); l.bind(('127.0.0.1',s.http)); l.listen(20)
        while True: c,_=l.accept(); threading.Thread(target=s.req,args=(c,),daemon=True).start()
    def req(s,c):
        b=b''
        while b'\r\n\r\n' not in b: b+=c.recv(65536)
        h,b=b.split(b'\r\n\r\n',1); h=h.decode(); n=int(re.search(r'Content-Length: (\d+)',h)[1])
        while len(b)<n: b+=c.recv(65536)
        m,path=h.split(' ')[:2]
        if s.offline and '/api/token' not in path: c.close(); return
        st,v=s.route(m,path,json.loads(b) if b[:1]==b'{' else None); d=b'' if v is None else json.dumps(v).encode()
        c.sendall(f'HTTP/1.1 {st} X\r\n\r\n'.encode()+d); c.close()
    def tr(s,i): x=s.S(i); return {'name':x['title'],'uri':f'spotify:track:{i}','duration_ms':x['ms'],'artists':[{'name':x['by'],'uri':'spotify:artist:'+re.sub('[^A-Za-z0-9]','',x['by'])}],'album':{'images':[],'uri':'spotify:album:al'},'is_playable':not i.endswith('77'),'is_local':False}
    def route(s,m,path,body):
        u=urllib.parse.urlparse(path); q=dict(urllib.parse.parse_qsl(u.query)); p=u.path.replace('/v1',''); s.asked.append((m,p,q))
        if p=='/api/token': return 200,{'access_token':'a','expires_in':3600}
        at,lim=int(q.get('offset',0)),int(q.get('limit',20)); pg=lambda ids,w: (200,{'total':len(ids),'items':[w(s.tr(i)) for i in ids[at:at+lim]]})
        ent=lambda k,i,n,**x: {'uri':f'spotify:{k}:{i}','id':i,'name':n,'type':k,'images':[],**x}
        if s.noscope and (m!='GET' or 'following' in p) and ('playlists' in p or 'following' in p): return 403,{'error':{'status':403,'message':'Insufficient client scope'}}
        if p=='/api/search': s.sung=q; return 200,[{'duration':s.S(s.cur or 'x')['ms']/1000,'syncedLyrics':'\n'.join(f'[00:{i*4:02}.00]line {i}' for i in range(1,14)),'plainLyrics':'x'}] if s.words else []
        if p=='/me/player/queue' and m=='POST': s.lock.acquire(); s.q.append(q['uri'].split(':')[-1]); s.tell(); s.lock.release(); return 204,None
        if p.endswith('/items') and m=='PUT': l=s.lists[p.split('/')[2]]; x=l.pop(body['range_start']); l.insert(body['insert_before']-(body['insert_before']>body['range_start']),x); return 200,{}
        if p.startswith('/shows/') and p.endswith('/episodes'): return 200,{'total':5,'items':[{'name':f'Episode {i}','uri':f'spotify:episode:E{i}','duration_ms':3600000,'type':'episode','images':[],'release_date':'2026-12-01'} for i in range(5)] if at==0 else []}
        if p.startswith('/shows/'): return 200,ent('show','sh1','Show',publisher='P')
        if p.startswith('/repos/'): return 200,{'tag_name':s.newest}
        if p=='/me': return 200,{'id':'me'}
        if p=='/me/playlists' and m=='POST': s.lists['new1']=[]; s.made.append(body['name']); return 201,{'id':'new1'}
        if p=='/me/playlists': return 200,{'total':1,'next':None,'items':[ent('playlist','mine','My list',owner={'id':'me','display_name':'Me'},items={'total':260})]+[ent('playlist','new1',n,owner={'id':'me','display_name':'Me'},items={'total':len(s.lists.get('new1',[]))}) for n in s.made]}
        if p.endswith('/items') and m=='POST': assert len(body['uris'])<=100; s.lists[p.split('/')[2]]+= [u.split(':')[-1] for u in body['uris']]; return 201,{}
        if p.endswith('/items') and m=='DELETE': s.lists[p.split('/')[2]]=[x for x in s.lists[p.split('/')[2]] if f'spotify:track:{x}' not in [i['uri'] for i in body['items']]]; return 200,{}
        if p=='/me/library' and m!='GET': s.saved.append((m,q['uris'])); return 200,{}
        if p=='/artists': return 200,{'artists':[ent('artist',i,'Artist '+i) for i in q['ids'].split(',')]}
        if p.startswith('/artists/') and p.endswith('/albums'): g=q['include_groups']; return 200,{'total':3,'items':[ent('album',f'{g}{at+i}',f'{g} {at+i}',artists=[{'name':'A','uri':'spotify:artist:A'}],release_date=time.strftime('%Y-%m-%d')) for i in range(3)] if at<10 else []}
        if p.startswith('/artists/'): i=p.split('/')[2]; return 200,ent('artist',i,s.cat.get('name:'+i,'Artist '+i))
        if p.startswith('/tracks/'): return 200,s.tr(p.split('/')[2])
        if p=='/search' and ',' in q.get('type',''): ids=[f'F{hash_(q["q"])%90+i}' for i in range(10)]; return 200,{'best_match':{'items':[ent('artist','best','Best Match')]},'tracks':{'items':[s.tr(i) for i in ids]},'artists':{'items':[ent('artist',f'ar{i}',f'Artist {i}') for i in range(3)]},'albums':{'items':[ent('album',f'al{i}',f'Album {i}',artists=[]) for i in range(3)]},'playlists':{'items':[None,ent('playlist','pub1','Pub',owner={'id':'x','display_name':'X'})]},'shows':{'items':[ent('show','sh1','Show',publisher='P')]}}
        if p=='/me/tracks': return pg(s.lists['liked'],lambda t:{'track':t})
        if p=='/me/top/tracks': return pg(s.top[q['time_range']],lambda t:t)
        if p=='/me/top/artists': return 200,{'items':[{'name':f'Artist {i}','uri':f'spotify:artist:{i}','images':[]} for i in range(20)]}
        if p=='/search' and q.get('type')=='playlist': s.wanted.add(q['q']); return 200,{'playlists':{'items':[{'id':f'pub{hash_(q["q"])%50+i}','name':'x','uri':f'spotify:playlist:pub{i}','images':[],'owner':{'id':'someone'},'items':{'total':100}} for i in range(5)]}}
        if p.startswith('/playlists/pub'): k=int(p.split('/')[2][3:]); ids=[f'N{(k*37+i*13)%900}' for i in range(90)]; [s.cat.setdefault(i,{**song(i),'by':f'Near {int(i[1:])%70}'}) for i in ids]; own=[f'N9{hash_(w)%1000:03}' for w in s.wanted]; [s.cat.setdefault(i,{**song(i),'by':w}) for i,w in zip(own,s.wanted)]; return 200,{'items':[{'item':s.tr(i)} for i in ids+own]}
        if p=='/search': a=re.search('"(.*)"',q.get('q',''));a=a[1] if a else 'x'; ids=[f'S{a[-2:].strip()}x{at+i}' for i in range(10)]; [s.cat.setdefault(i,song(i,a)) for i in ids]; return 200,{'tracks':{'total':90,'items':[s.tr(i) for i in ids]}}
        if p.startswith('/playlists/theirs'): return 403,{}
        if p.startswith('/playlists/mine'): return pg(s.lists['mine'],lambda t:{'item':t})
        if p.startswith('/albums/album'): return pg(s.lists['album'],lambda t:t)
        if p=='/me/player/devices': return 200,{'devices':[{'name':'Hum','id':'dev'}] if s.up else []}
        if p=='/me/player/play':
            if not s.up: return 404,{}
            with s.lock: s.log.append(body); s.starts+=1; s.play(body)
            return 204,None
        if p=='/me/library/contains': return 200,[False]
        return 200,{'items':[]}
    # -- player
    def serve_ws(s):
        l=socket.socket(); l.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1); l.bind(('127.0.0.1',s.eng)); l.listen(5)
        while True:
            c,_=l.accept()
            try: s.player(c)
            except Exception as e:
                isinstance(e,ConnectionError) or print('RIG',repr(e))
            with s.lock: s.ws=None; s.reset()
    def player(s,c):
        b=b''
        while b'\r\n\r\n' not in b:
            d=c.recv(4096)
            if not d: return
            b+=d
        k=re.search(rb'Sec-WebSocket-Key: (\S+)',b)[1]; a=base64.b64encode(hashlib.sha1(k+b'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest()).decode()
        c.sendall(f'HTTP/1.1 101 X\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {a}\r\n\r\n'.encode())
        with s.lock: s.ws=c; s.reset(); s.say({'type':'auth_state','logged_in':True}); s.snap()
        time.sleep(.15); s.up=True
        def rd(n):
            o=b''
            while len(o)<n:
                d=c.recv(n-len(o))
                if not d: raise ConnectionError
                o+=d
            return o
        while True:
            h=rd(2); n=h[1]&127
            if n==126: n=struct.unpack('>H',rd(2))[0]
            m=rd(4); d=bytes(x^m[i%4] for i,x in enumerate(rd(n)))
            if h[0]&15==1:
                with s.lock: s.cmd(json.loads(d))
    def say(s,v):
        if not s.ws: return
        d=json.dumps(v).encode(); h=b'\x81'+(bytes([len(d)]) if len(d)<126 else b'\x7e'+struct.pack('>H',len(d)) if len(d)<65536 else b'\x7f'+struct.pack('>Q',len(d)))
        try: s.ws.sendall(h+d)
        except OSError: pass
    def it(s,i,bare=False):
        x=s.S(i); d={'playback':{'duration_ms':x['ms']}}
        if not bare: d.update(identity={'name':x['title']},creators=[{'entity':{'decorations':{'identity':{'name':x['by']}}}}])
        return {'uri':f'spotify:{"episode" if i[0]=="E" else "track"}:{i}','entity_type':'track','decorations':d}
    def now(s): return s.p+(time.time()-s.t)*1000 if s.status=='playing' else s.p
    def pos(s): return {'position_ms':s.now(),'timestamp_ms':time.time()*1000,'speed':1.0 if s.status=='playing' else 0.0}
    def snap(s): s.say({'type':'playback_state','status':s.status,**({'item':s.it(s.cur)} if s.cur else {}),'position':s.pos(),'volume':60,'options':{'shuffle':s.shuffle,'repeat':s.rep},'context':{'uri':s.ctxuri}})
    def opts(s): s.say({'type':'options_changed','options':{'shuffle':s.shuffle,'repeat':s.rep}})
    def ahead(s):
        # On repeat, the real player names its list over and over.
        a=s.q+(s.ctx[s.i+1:] if s.ctx else [])
        while s.rep=='context' and s.ctx and len(a)<75: a=a+s.ctx
        return a
    def tell(s,lim=10): a=s.ahead(); s.say({'type':'queue_changed','upcoming':[{'source':'context','item':s.it(i)} for i in (a[:lim] if lim else a)]})
    def on(s,i,p=0,st='playing'):
        # The song is named bare first and in full a moment later, as the real player does.
        s.cur=i; s.p=p; s.t=time.time(); s.status='buffering'; s.say({'type':'track_changed','item':s.it(i,True)}); s.say({'type':'playback_changed','status':'buffering'})
        s.status=st; s.t=time.time(); s.say({'type':'playback_changed','status':st}); s.say({'type':'position_sync','position':s.pos()}); s.snap(); s.tell()
    def play(s,b):
        ids=[u.split(':')[-1] for u in b['uris']] if 'uris' in b else list(s.lists[b['context_uri'].split(':')[-1]])
        assert len(ids)<=100 or 'uris' not in b, 'too many songs at once'
        s.ctxuri=b.get('context_uri','spotify:webapi:abc'); s.say({'type':'context_changed','context':{'uri':s.ctxuri}})
        s.i=ids.index(b['offset']['uri'].split(':')[-1]) if 'offset' in b else 0; s.ctx=ids
        s.on(ids[s.i],0 if s.forget else b.get('position_ms',0))
        if s.shuffle: s.mixup()
    def mixup(s): r=[x for x in s.ctx if x!=s.cur]; random.shuffle(r); s.ctx=[s.cur]+r; s.i=0
    def step(s,d):
        if d>0 and s.q: s.guest=True; return s.on(s.q.pop(0))
        if not s.ctx: return
        # Back from a song out of the queue leads to the list, not to the song before it.
        if d<0 and s.guest: s.guest=False; return s.on(s.ctx[s.i])
        s.guest=False
        if s.i+d>=len(s.ctx):
            s.i=0; return s.on(s.ctx[0],0,'playing' if s.rep=='context' else 'paused')
        s.i=max(0,s.i+d); s.on(s.ctx[s.i])
    def cmd(s,v):
        c=v['command']; s.log.append(v)
        if s.stale and c=='play': return
        if c in('play','pause') and s.cur: s.p=s.now(); s.t=time.time(); s.status='playing' if c=='play' else 'paused'; s.say({'type':'playback_changed','status':s.status}); s.say({'type':'position_sync','position':s.pos()})
        if c=='play' and s.forget: s.p=0; s.t=time.time(); s.say({'type':'position_sync','position':s.pos()})
        if c=='skip_next': s.step(1)
        if c=='skip_prev': s.step(-1)
        if c=='seek' and s.cur: s.p=v['position_ms']; s.t=time.time(); s.say({'type':'position_sync','position':s.pos()})
        if c=='set_shuffle': 
            if v['enabled'] and not s.shuffle and s.ctx: s.shuffle=True; s.mixup(); s.tell()
            s.shuffle=v['enabled']; s.opts()
        if c=='set_repeat_context': s.rep='context' if v['enabled'] else ('off' if s.rep=='context' else s.rep); s.opts()
        if c=='set_repeat_track': s.rep='track' if v['enabled'] else ('off' if s.rep=='track' else s.rep); s.opts()
        if c=='add_to_queue': s.q.append(v['uri'].split(':')[-1]); s.tell()
        if c=='get_queue': s.tell(v.get('limit',0))
    def clock(s):
        while True:
            time.sleep(.02)
            with s.lock:
                if s.status=='playing' and s.cur and s.now()>=s.S(s.cur)['ms']: s.on(s.cur) if s.rep=='track' else s.step(1)
    def near(s,left=300):
        with s.lock: s.p=s.S(s.cur)['ms']-left; s.t=time.time(); s.say({'type':'position_sync','position':s.pos()})
    def kill(s): s.ws.shutdown(socket.SHUT_RDWR)
    # -- Hum
    def begin(s,fresh=True,**data):
        if fresh: shutil.rmtree(s.root+'/data',ignore_errors=True)
        os.makedirs(s.root+'/data',exist_ok=True); os.makedirs(s.root+'/engine',exist_ok=True)
        if not os.path.exists(s.root+'/engine/soloist.exe'): shutil.copy(f'{N}/soloist.exe',s.root+'/engine/')
        base={'session':'x'}
        if fresh: base['settings']='client=x\nkeyed=1\npaired=1\nvolume=60\n'
        for k,v in {**base,**data}.items(): open(f'{s.root}/data/{k}','w',encoding='utf-8',newline='').write(v)
        s.proc=subprocess.Popen([EXE],env={**os.environ,'HUM_ROOT':s.root,'HUM_FAKE':str(s.http),'HUM_CTL':str(s.ctl),'HUM_ENGINE':f'127.0.0.1:{s.eng}'})
        for _ in range(200):
            try: s.c=socket.create_connection(('127.0.0.1',s.ctl)); break
            except OSError: time.sleep(.02)
        s.f=s.c.makefile('rw',encoding='utf-8',newline='\n')
    def do(s,cmd='state'):
        s.f.write(cmd+'\n'); s.f.flush(); o={}
        while True:
            l=s.f.readline()
            if not l or l=='\n': return o
            k,v=l.rstrip('\n').split('=',1); o[k]=v.split(',') if k in('queue','past') and v else [] if k in('queue','past') else v
    def end(s,cmd='quit'):
        if cmd=='kill': s.proc.kill()
        else:
            try: s.do('quit')
            except OSError: pass
        s.proc.wait(5); s.c.close()
    def till(s,what,f,t=12):
        e=time.time()+t
        while time.time()<e:
            o=s.do()
            if f(o): return o
            time.sleep(.03)
        raise AssertionError(f'{what}\n   {o}\n   real: {s.cur} {s.status} {s.now():.0f} ahead {len(s.ahead())} log {s.log[-4:]}')
    def ok(s,what,c,extra=''):
        if not c: raise AssertionError(f'{what} {extra}')
        print(f'  ok  {what}')
    def live(s,what='plays',f=lambda o:True): return s.till(what,lambda o:o['playing']=='true' and o['synced']=='true' and s.status=='playing' and o['song']==s.cur and f(o))
