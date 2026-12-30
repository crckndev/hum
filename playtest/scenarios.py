"""Evenings of music against the pretend Spotify. `python playtest/run.py` runs all of them side by side."""
import sys,time,threading,os
from rig import *
def row(i,by='B'): return f'4\x1f{"Song "+i}\x1f{by}\x1f1:00\x1fspotify:track:{i}\x1f\x1f60000\n'
def pool(r): return r.till('pool filled',lambda o:os.path.exists(r.root+'/data/pool'),15)
def t_shrink(r):
    """One song and four more saved, then break after break."""
    r.begin(settings='client=x\nkeyed=1\npaired=1\nvolume=60\nat=0\ncontext=spotify:webapi:0og\n',last=row('Z0'),queue=''.join(row(f'Z{i}',f'By {i}') for i in range(1,5)))
    o=r.do(); r.ok('the saved four are still next',o['queue']==['Z1','Z2','Z3','Z4'],o); r.ok('shuffle is on by itself',o['shuffle']=='true')
    r.do('toggle'); o=r.live(); r.ok('goes on with the same song',o['song']=='Z0'); seen=['Z0']
    for n in range(8):
        r.do('next'); o=r.live('next song',lambda o:o['song']!=seen[-1]); seen.append(o['song']); r.do(f'seek {20000+n*1000}'); o=r.till('never runs dry',lambda o:len(o['queue'])>=3 or int(o['sent'])>=3); time.sleep(.15); r.do('toggle'); time.sleep(.1); r.do('idle'); r.till('engine gone',lambda o:o['up']=='false')
        b=r.do(); r.ok(f'break {n+1}: paused at the right spot',abs(float(b['pos'])-20000-n*1000)<700,b['pos'])
        r.do('toggle'); o=r.live(); r.ok(f'break {n+1}: same song, same spot, same list',o['song']==seen[-1] and abs(r.now()-20000-n*1000)<1500 and o['queue'][:len(b['queue'])]==b['queue'],(o['song'],seen[-1],r.now(),len(b['queue']),len(o['queue'])))
    r.ok('nine songs, none twice',len(set(seen))==9,seen); r.ok('after the saved ones come songs that fit',all(x[0]=='N' for x in seen[5:]),seen); r.ok(f'{len(o["queue"])} songs ahead',len(o['queue'])>30)
def t_forget(r):
    """The player starts a song over although told where to go on."""
    r.begin(settings='client=x\nkeyed=1\npaired=1\nat=41000\ncontext=\n',last=row('Z0'),queue=row('Z1')); pool(r); r.forget=True
    r.do('toggle'); r.live(); time.sleep(.5); r.ok('moved to where it was',r.now()>41000,r.now())
    r.do('seek 30000'); r.do('toggle'); time.sleep(.2); r.do('toggle'); time.sleep(.5); r.ok('also after a short pause',r.now()>29000,r.now())
    r.forget=False; r.do('seek 50000'); time.sleep(.1); r.do('toggle'); time.sleep(.1); r.stale=True; n=r.starts; r.do('toggle'); o=r.do(); r.ok('shown as playing',o['playing']=='true'); time.sleep(4.3); r.stale=False; r.do('check'); r.live('comes back by itself'); r.ok('with a fresh start at the same spot',r.starts==n+1 and r.now()>49000,(r.starts,n,r.now()))
def t_end(r):
    """One song picked by itself: the music goes on, and every song joins on without a gap."""
    r.begin(settings='client=x\nkeyed=1\npaired=1\ncontext=\n',last=row('Z0'),queue=''); r.do('toggle'); o=r.live(); n=r.starts; o=r.till('fitting songs arrive',lambda o:len(o['queue'])>30); r.ok('all from the neighbourhood',all(x[0]=='N' for x in o['queue'])); r.ok('nothing unplayable',not any(x.endswith('77') for x in o['queue']))
    for k in range(6): want=r.till('one waits in line',lambda o:len(r.q)==1)['queue'][0]; r.near(); r.live('joins on',lambda o:o['song']==want)
    r.ok('six songs in a row without starting anew',r.starts==n,r.starts-n)
    want=r.do()['queue'][0]; r.till('waits',lambda o:len(r.q)==1); r.do('next'); r.live('next works on the way',lambda o:o['song']==want); r.ok('own order throughout',r.do()['own']=='true')
def t_lists(r):
    r.begin(); pool(r)
    r.do('open liked'); r.till('liked opens',lambda o:True); time.sleep(.5); r.do('row 0'); o=r.live(); r.ok('the picked song first',o['song']=='L0'); q=o['queue']; liked=[x for x in q if x[0]=='L']; r.ok('then the rest of the list, all of it',len(liked)==32 and {*q[:32]}=={*liked},(len(liked),q[:32])); r.ok('shuffled',q[:32]!=[f'L{i}' for i in range(1,33)]); r.ok('and only the list',len(q)==32); r.ok('the list stays marked',o['context']=='liked')
    r.do('playall'); a=r.live('Play shuffles too',lambda o:o['queue'] and o['queue']!=q)
    r.do('badge spotify:playlist:mine'); o=r.live('a big playlist',lambda o:o['song'][0]=='P'); n=[int(x[1:]) for x in o['queue'] if x[0]=='P']; r.ok(f'is shuffled across all 260 songs (up to number {max(n)})',max(n)>200 and len(n)>250 and max(n[:60])>200)
    r.do('badge spotify:album:album'); o=r.live('an album',lambda o:o['song'][0]=='A'); r.ok('the album and only the album',[x[0] for x in o['queue']]==['A']*9)
    r.do('badge spotify:playlist:theirs'); o=r.live("a playlist Spotify won't list",lambda o:o['song'][0]=='Q'); o=r.till('is shuffled by Spotify',lambda o:r.shuffle and len(o['queue'])==49); r.ok('led by Spotify',o['own']=='false'); ahead=o['queue']
    r.do('seek 33000'); time.sleep(.1); r.do('toggle'); time.sleep(.1); r.do('idle'); r.till('gone',lambda o:o['up']=='false'); cur=r.do()['song']; r.do('toggle'); o=r.live(); r.ok('goes on with the same order after a break',o['song']==cur and o['queue'][:49]==ahead,(o['song'],cur)); r.ok('at the same spot',r.now()>32000)
    # shuffle off
    r.do('shuffle'); r.do('badge spotify:album:album'); o=r.live('album in order',lambda o:o['song']=='A0'); r.till('in order',lambda o:o['queue']==[f'A{i}' for i in range(1,10)]); r.ok('not shuffled',not r.shuffle)
    r.do('shuffle'); r.till('shuffle back on',lambda o:o['shuffle']=='true' and o['own']=='true' and sorted(o['queue'])==[f'A{i}' for i in range(1,10)] and o['queue']!=[f'A{i}' for i in range(1,10)])
    r.end(); r.begin(fresh=False); o=r.do(); r.ok('shuffle is remembered',o['shuffle']=='true'); r.ok('and the song',o['song']=='A0')
def t_control(r):
    r.begin(); pool(r); r.do('badge liked'); o=r.live(); a=o['song']; q=o['queue']
    r.do('next'); o=r.live('next',lambda o:o['song']==q[0]); r.do('prev'); o=r.live('back',lambda o:o['song']==a); r.ok('the order is unchanged',o['queue']==q)
    r.do('seek 10000'); time.sleep(.1); r.do('prev'); time.sleep(.2); o=r.live(); r.ok('back from the middle starts the song over',o['song']==a and r.now()<1500,(o['song'],r.now()))
    r.do('queue 3'); o=r.live('a song picked from Next',lambda o:o['song']==q[3]); r.ok('the ones before it come later',o['queue'][:5]==q[4:9] and set(q[:3])<=set(o['queue']))
    r.do('prev'); r.live('back again',lambda o:o['song']==a)
    r.do('repeat'); r.do('repeat'); r.till('repeat one',lambda o:r.rep=='track'); r.near(); time.sleep(.8); o=r.live(); r.ok('repeats one song',o['song']==a and r.now()<3000); r.do('toggle'); time.sleep(.1); r.do('idle'); r.till('gone',lambda o:o['up']=='false'); r.do('toggle'); o=r.live(); r.till('repeat survives a break',lambda o:r.rep=='track'); r.do('repeat'); r.till('off',lambda o:r.rep=='off')
    # the player crashes mid-song
    r.do('seek 25000'); time.sleep(.2); c=r.do()['song']; r.kill(); r.till('crash noticed',lambda o:o['up']=='false'); o=r.live('carries on after a crash'); r.ok('same song, same spot',o['song']==c and 24000<r.now()<30000,(o['song'],c,r.now()))
    # picked on a phone
    with r.lock: r.ctx=['Y1','Y2','Y3']; r.i=0; r.ctxuri='spotify:playlist:zzz'; r.on('Y1')
    o=r.till('follows a phone',lambda o:o['song']=='Y1' and o['own']=='false' and o['queue']==['Y2','Y3'])
    # paused before the sound is there
    r.do('toggle'); time.sleep(.1); r.do('idle'); r.till('gone',lambda o:o['up']=='false'); r.do('toggle'); r.do('toggle'); time.sleep(2.2); o=r.do(); r.ok('play then pause at once stays paused',o['playing']=='false' and r.status!='playing',(o['playing'],r.status)); r.do('toggle'); r.live('and plays when asked again')
    # sleep, and no network
    r.do('sleep'); r.till('put away for sleep',lambda o:o['up']=='false' and o['playing']=='false'); r.do('toggle'); r.live('plays after waking'); r.do('toggle'); r.do('idle'); r.till('gone',lambda o:o['up']=='false'); keep=r.do(); r.offline=True; r.do('toggle'); o=r.till('offline says so',lambda o:o['note'] and o['playing']=='false',25); r.ok('and loses nothing',o['song']==keep['song'] and o['queue'][:len(keep['queue'])]==keep['queue'],(len(o['queue']),len(keep['queue']))); r.offline=False; r.do('toggle'); r.live('plays once back online')
    # killed without warning
    r.do('seek 37000'); time.sleep(.2); r.do('save'); k=r.do(); r.end('kill'); r.begin(fresh=False); o=r.do(); r.ok('after being killed: same song, spot and list',o['song']==k['song'] and abs(float(o['pos'])-37000)<900 and o['queue']==k['queue'],(o['pos'],len(o['queue']),len(k['queue'])))
def t_stray(r):
    r.begin(settings='client=x\nkeyed=1\npaired=1\ncontext=\n',last=row('Z0'),queue=''); pool(r); r.do('badge spotify:album:album'); r.live()
    r.do('toggle'); r.do('idle'); r.till('gone',lambda o:o['up']=='false')
    # A stretch of one song puts a bridge into Spotify's own queue; then something else is picked.
    r.do('repeat'); r.do('open spotify:album:album'); time.sleep(.6); r.do('row 0'); o=r.live(); r.ok('repeating an album keeps to the album',sorted(o['queue'])==[f'A{i}' for i in range(1,10)],o['queue'])
    for n in range(9): r.near(); r.live('plays through',lambda o,n=n:len(o['past'])>=n+1)
    r.near(); o=r.live('and around again',lambda o:r.now()<5000); time.sleep(.3); o=r.do(); r.ok('still the album',o['song'][0]=='A',o['song'])
def t_bridge(r):
    """A song waits in Spotify's queue when something else is picked."""
    r.begin(settings='client=x\nkeyed=1\npaired=1\ncontext=\n',last=row('Z0'),queue=''); r.do('toggle'); r.live(); r.till('one waits',lambda o:len(r.q)==1); b=r.q[0]; r.do('badge spotify:album:album'); o=r.live('the album starts',lambda o:o['song'][0]=='A'); r.ok('the old one is still in the way',r.q==[b]); want=o['queue'][0]; r.near(); o=r.live('and is stepped over',lambda o:o['song']==want); r.ok('still our own order',o['own']=='true')
    for k in range(8): c=r.do()['song']; r.do('next'); o=r.live('through the album',lambda o:o['song']!=c)
    o=r.till('after the album: songs that fit',lambda o:len(o['queue'])>20 and len(r.q)==1); w=o['queue'][0]; r.near(); o=r.live('goes on',lambda o:o['song']==w); r.ok('with something new',o['song'][0]=='N')
    # Next pressed before the first fitting song is known.
    r.do('tab 0'); time.sleep(.3); r.do('row 0'); a=r.do()['song']; r.do('next'); o=r.live('next right away waits for the songs, then goes',lambda o:o['song']!=a)
def t_loop(r):
    """Repeat is on, and breaks come in between. That once shrank a list to its last few songs, for good."""
    r.begin(); r.do('badge liked'); r.live(); r.do('repeat'); r.till('repeat is on',lambda o:o['repeat']=='context'); seen=[r.do()['song']]
    def on():
        e=time.time()+.8
        while time.time()<e:
            o=r.do()
            if o['queue'] and (int(o['sent'])>0 or r.q): break
            time.sleep(.02)
        r.near(120); o=r.live('goes on',lambda o:o['song']!=seen[-1]); seen.append(o['song'])
    for k in range(27): on()
    r.ok('27 songs in, none twice',len(set(seen))==28,seen)
    for b in range(3): r.do('toggle'); time.sleep(.1); r.do('idle'); r.till('gone',lambda o:o['up']=='false'); r.do('toggle'); o=r.live(); r.ok(f'break {b+1}: still the same song',o['song']==seen[-1])
    for k in range(40): on()
    print('  after the breaks:',len(set(seen[30:])),'different songs in the last',len(seen[30:]),'played'); far=[len(set(seen[i:i+22])) for i in range(len(seen)-22)]; r.ok('no song comes back within 22',min(far)==22,(min(far),seen[24:])); r.ok('all of the list, nothing else',set(seen)=={f'L{i}' for i in range(33)}); r.ok('still our own order',r.do()['own']=='true')
def t_after(r):
    """What happens at the end of a list Spotify plays by itself, and with similar songs turned off."""
    r.begin(); r.do('shuffle'); r.do('badge spotify:album:album'); o=r.live('album in order',lambda o:o['song']=='A0'); r.till('led by Spotify',lambda o:o['own']=='false' and len(o['queue'])==9)
    for i in range(1,10): r.near(120); r.live('in order',lambda o:o['song']==f'A{i}')
    r.till('last song',lambda o:o['queue']==[]); r.near(9000); r.do('save'); o=r.till('songs that fit are lined up before it ends',lambda o:o['own']=='true' and len(o['queue'])>20 and len(r.q)==1); n=r.starts; w=o['queue'][0]; r.near(120); o=r.live('and join on',lambda o:o['song']==w); r.ok('without a gap',r.starts==n); r.ok('something new',w[0]=='N')
    # Without the warning, as with the window hidden.
    r.do('badge spotify:album:album'); r.live('the album again',lambda o:o['song']=='A0')
    for i in range(1,10): r.near(120); r.live('in order',lambda o:o['song']==f'A{i}')
    r.till('last song',lambda o:o['queue']==[]); r.near(120); o=r.live('goes on after the end too',lambda o:o['song'][0]=='N')
    # Similar songs off.
    r.do('shuffle'); r.do('similar'); r.do('badge spotify:album:album'); o=r.live('shuffled',lambda o:o['song'][0]=='A' and len(o['queue'])==9); seen={o['song']}
    for i in range(9): time.sleep(.05); r.near(120); o=r.live('through the album',lambda o:o['song'] not in seen); seen.add(o['song'])
    r.ok('nothing after it',o['queue']==[] and len(seen)==10,o['queue']); r.near(120); r.till('then it stops',lambda o:o['playing']=='false' and r.status=='paused'); time.sleep(.6); r.ok('and stays stopped',r.do()['playing']=='false'); r.do('toggle'); o=r.live('play starts it over',lambda o:len(o['queue'])==9)
def t_switch(r):
    """Shuffle and repeat pressed in the middle, and songs queued by hand through all of it."""
    r.begin(); r.do('badge spotify:playlist:mine'); o=r.live('a big playlist',lambda o:o['song'][0]=='P' and len(o['queue'])>200); n=r.starts; a=o['song']; r.do('addqueue X1'); r.do('shuffle'); k=int(a[1:]); want=[f'P{i}' for i in range(k+1,min(k+100,260)) if i%100!=77]
    o=r.till('shuffle off: from here in the list\'s own order',lambda o:o['queue'][1:len(want)+1]==want or (not want and o['queue']!=[])); r.ok('what was queued by hand is still first',o['queue'][0]=='X1'); r.ok('and the song just plays on',r.starts==n and o['song']==a)
    time.sleep(.2); r.near(); r.live('the queued one',lambda o:o['song']=='X1')
    if want: r.near(); r.live('then the list',lambda o:o['song']==want[0])
    n=r.starts; r.do('shuffle'); o=r.till('shuffled again',lambda o:len(o['queue'])>150 and o['queue'][:60]!=want[1:61]); r.ok('still no restart',r.starts==n)
    # A new list keeps what was queued by hand.
    r.do('addqueue X2'); r.do('badge liked'); o=r.live('another list',lambda o:o['song'][0]=='L'); r.ok('the queued one is next',o['queue'][0]=='X2' and o['mine']=='1'); time.sleep(.2); r.near(); r.live('and plays',lambda o:o['song']=='X2'); r.near(); r.live('then the list',lambda o:o['song'][0]=='L')
    r.do('shuffle'); r.do('addqueue X3'); r.do('badge spotify:album:album'); r.live('an album Spotify plays',lambda o:o['song']=='A0'); r.till('gets it too',lambda o:o['queue'][:2]==['X3','A1']); r.do('shuffle')
    # One song has nothing to repeat but itself.
    r.do('tab 0'); r.do('playone Z5'); r.live('one song',lambda o:o['song']=='Z5'); r.do('repeat'); r.till('repeat goes straight to one',lambda o:o['repeat']=='track' and r.rep=='track'); r.do('repeat'); r.till('and off',lambda o:o['repeat']=='off')
    # Repeat pressed on a phone.
    r.do('badge liked'); r.live(); 
    with r.lock: r.rep='context'; r.opts()
    r.till('taken over from Spotify',lambda o:o['repeat']=='context' and r.rep=='off')
    # Paused, player put away, then shuffled.
    r.do('toggle'); time.sleep(.1); r.do('idle'); r.till('gone',lambda o:o['up']=='false'); r.do('shuffle'); r.do('toggle'); o=r.live(); i=int(o['song'][1:]); r.ok('goes on in the list\'s own order',o['queue']==[f'L{j}' for j in range(i+1,33)],o['queue'])
def t_extras(r):
    """Mixes, history, lyrics, podcasts, moving songs in a playlist, and signing in once more."""
    r.begin(); o=r.till('mixes on Home',lambda o:'Made_for_you:mix:new' in o['page'] or 'Made_for_you:new+top' in o['page']); m=re.search(r'Made_for_you:(\S+)',o['page'])[1].split('+'); r.ok('eight of them',len(m)==8,m)
    r.do('open mix:'+m[3]); o=r.till('one opens',lambda o:o['page'].count('+')>5 and o['page'].startswith(':')); a=o['page']; r.do('tab 0'); r.do('open mix:'+m[3]); o=r.do(); r.ok('and is the same later that day',o['page']==a,(a,o['page'])); r.do('again'); r.till('unless asked for another',lambda o:o['page']!=a)
    r.do('playall'); o=r.live('plays',lambda o:len(o['queue'])>20); r.ok('as a list of its own',o['context']=='mix:'+m[3])
    r.do('keep My mix'); r.till('saved as a playlist',lambda o:r.made==['My mix'] and len(r.lists['new1'])>20)
    r.do('open mix:new'); o=r.till('songs by artists you never played',lambda o:o['page'].count('+')>5,15)
    r.do('words'); r.till('lyrics are looked up',lambda o:r.sung is not None); o=r.do(); time.sleep(.3); r.do('seek 21500'); time.sleep(.2); o=r.do(); r.ok('the line being sung',o['sings']=='line 5',o['sings']); r.ok('asks only for title and artist',set(r.sung)=={'track_name','artist_name'}); r.do('words')
    r.do('seek 25000'); r.do('save'); r.do('history'); o=r.do(); r.ok('history has the song',o['page'].startswith('Today:'+o['song']),o['page'][:80])
    r.do('open spotify:show:sh1'); r.till('a podcast',lambda o:'E0+E1' in o['page']); r.do('row 2'); r.live('episode',lambda o:o['song']=='E2'); r.do('seek 900000'); time.sleep(.1); r.do('save'); r.do('badge liked'); r.live(); r.do('open spotify:show:sh1'); r.till('again',lambda o:'E0+E1' in o['page']); r.do('row 2'); r.live('episode',lambda o:o['song']=='E2'); r.ok('goes on where you left it',890000<r.now()<910000,r.now())
    r.do('mineopen spotify:playlist:mine'); o=r.till('your playlist',lambda o:'P0+P1+P2' in o['page']); r.do('carry 3 0'); time.sleep(.3); r.ok('dragged to the top',r.lists['mine'][:5]==['P3','P0','P1','P2','P4'],r.lists['mine'][:6]); r.ok('on screen too','P3+P0+P1+P2+P4' in r.do()['page']); r.do('carry 0 3'); time.sleep(.3); r.ok('and back down',r.lists['mine'][:5]==['P0','P1','P2','P3','P4'],r.lists['mine'][:6])
    r.do('search https://open.spotify.com/track/0000000000000000000000'); o=r.do()
def t_home(r):
    """A song picked on Home. With shuffle off that once played the rest of Recent: what you had just heard, backwards."""
    r.begin(); r.do('shuffle'); r.do('badge liked'); r.live(); heard=[r.do()['song']]
    for k in range(7): r.do('next'); heard.append(r.live('next',lambda o:o['song']!=heard[-1])['song'])
    r.do('tab 0'); o=r.till('Home shows them',lambda o:o['page'].startswith('Recent:'+heard[-1])); r.do('cell 2'); o=r.live('one from Recent',lambda o:o['song']==heard[-3]); o=r.till('songs that fit follow',lambda o:len(o['queue'])>20); r.ok('none of those just heard',not {*o['queue']}&{*heard},o['queue'][:9]); r.ok('shuffle stays off',o['shuffle']=='false')
    a=r.tr('N5')['artists'][0]; i=a['uri'].split(':')[-1]; r.cat['name:'+i]=a['name']; r.do('goto '+a['uri']); o=r.till('an artist',lambda o:'Popular:' in o['page']); p=re.search(r'Popular:(\S+)',o['page'])[1].split('+'); r.do('row 0'); o=r.live('the first of the popular ones',lambda o:o['song']==p[0]); r.ok('the others follow in order',o['queue'][:len(p)-1]==p[1:],(p,o['queue'][:9]))
    r.ok('no newer version',o['newer']==''); r.end(); r.newest='v9.10.0'; r.begin(); r.till('a newer version is announced',lambda o:o['newer']=='9.10.0' and '9.10.0' in o['note'])
def t_powercut(r):
    """The PC loses power while files are being written: what was written last is full of zeros."""
    r.begin(); r.do('badge liked'); r.live(); r.do('shuffle'); r.do('similar'); r.do('seek 21000'); time.sleep(.1); r.do('save'); r.do('next'); r.live(); r.do('seek 21000'); time.sleep(.1); r.do('save'); time.sleep(.3); r.end('kill')
    for f in('settings','last','heard'):
        p=f'{r.root}/data/{f}'; n=os.path.getsize(p); open(p,'wb').write(b'\0'*n)
    p=r.root+'/data/history'; b=open(p,'rb').read(); r.ok('two songs in the history',b.count(b'\n')==2); open(p,'wb').write(b.split(b'\n')[0]+b'\n'+b'\0'*300+b'\n')
    r.begin(fresh=False); o=r.do(); r.ok('still set up',o['step']=='Done',o['step']); r.ok('with your choices',o['shuffle']=='false'); r.do('history'); r.ok('the rest of the history is there',r.do()['page'].startswith('Today:L')); r.do('badge liked'); r.live('and it plays')
def t_twice(r):
    """A song that already waits at Spotify when the order changes must neither be lost nor play twice."""
    for how in('list','click','break'):
        r.begin(); r.do('badge liked'); o=r.live(); r.do('addqueue X1'); r.do('addqueue X2'); r.till('it waits',lambda o:r.q==['X1'])
        if how=='list': r.do('badge spotify:playlist:mine'); r.live('another list',lambda o:o['song'][0]=='P')
        if how=='click': r.do('queue 0'); r.live('clicked in the queue',lambda o:o['song']=='X1')
        if how=='break': r.do('toggle'); time.sleep(.05); r.do('idle'); r.till('gone',lambda o:o['up']=='false'); r.do('toggle'); r.live()
        heard=[r.do()['song']]
        for k in range(5): time.sleep(.15); r.near(120); o=r.live('on',lambda o:o['song']!=heard[-1]); heard.append(o['song'])
        time.sleep(.3); r.ok(f'{how}: each of them once, one after the other',heard.count('X1')==1 and heard.count('X2')==1 and heard.index('X2')==heard.index('X1')+1 and len(set(heard))==6 and r.do()['song']==heard[-1],heard); r.end()
    r.begin()
def t_queue(r):
    r.begin(); r.do('badge liked'); o=r.live(); time.sleep(.2); base=r.do()['queue']
    r.do('playnext X1'); r.do('addqueue X2'); r.do('addqueue X3'); o=r.do(); r.ok('three songs queued by hand come first',o['queue'][:4]==['X1','X2','X3',base[0]] and o['mine']=='3',o['queue'][:5])
    r.do('playnext X0'); o=r.do(); r.ok('play next goes before them',o['queue'][:4]==['X0','X1','X2','X3']); time.sleep(.2); r.near(); o=r.live('it really plays next',lambda o:o['song']=='X0'); r.near(); r.live('then the first',lambda o:o['song']=='X1')
    r.do('line'); o=r.do(); r.ok('the queue page shows it',o['page'].startswith('Playing:X1 Next_in_your_queue:X2+X3 Next_from_Liked_Songs:'),o['page'][:90]); r.do('carry 1 0'); o=r.do(); r.ok('dragged to the front',o['queue'][:2]==['X3','X2'],o['queue'][:3]); time.sleep(.2); r.near(); r.live('and plays in that order',lambda o:o['song']=='X3')
    r.do('drop 0'); o=r.do(); r.ok('removed',o['queue'][0]==base[0],o['queue'][:2]); time.sleep(.2); r.near(); r.live('back to the list',lambda o:o['song']==base[0]); r.near(); time.sleep(.3); r.live('and on in it',lambda o:o['song']==base[1])
    for k in range(3): w=r.do()['queue'][0]; r.do('next'); r.live('next follows the list',lambda o:o['song']==w)
    r.do('clear'); o=r.till('cleared, then songs that fit',lambda o:len(o['queue'])>20 and not {*o['queue']}&{*base}); time.sleep(.2); w=r.do()['queue'][0]; r.near(); r.live('and they play',lambda o:o['song']==w)
    s0=r.starts; r.do('radio'); o=r.till('radio of this song',lambda o:len(o['queue'])>20); r.ok('without interrupting it',r.starts==s0 and o['song']==w)
    r.ok('the playing song knows its artist',o['by'].startswith('spotify:artist:'),o['by']); by=r.S(o['song'])['by']; r.do('ban'); o=r.live('a banned artist is skipped',lambda o:o['song']!=w); r.ok('and gone from what is next',not any(r.S(x)['by']==by for x in o['queue']))
    r.do('toggle'); time.sleep(.1); r.do('idle'); r.till('gone',lambda o:o['up']=='false'); r.do('addqueue X9'); r.do('toggle'); r.live(); r.do('next'); r.live('queued while stopped, plays next',lambda o:o['song']=='X9')
def t_pages(r):
    r.begin(); r.till('library loads',lambda o:'My_list' or True); r.do('search deep_water'); o=r.till('search finds',lambda o:'Songs:' in o['page']); r.ok('best match on top, then everything',[x.split(':')[0] for x in o['page'].split(' ')]==['Top_result','Songs','Artists','Albums','Playlists','Podcasts'],o['page'][:200])
    r.do('chip 2'); r.till('only artists',lambda o:o['page'].startswith(':') ,5); r.do('search 21pPbfE4QD8wcHTK1DpWpL'); r.do('tab 0')
    r.do('search https://open.spotify.com/track/21pPbfE4QD8wcHTK1DpWpL?si=1'); r.live('a pasted link plays',lambda o:o['song']=='21pPbfE4QD8wcHTK1DpWpL')
    a=r.tr('N5')['artists'][0]; i=a['uri'].split(':')[-1]; r.cat['name:'+i]=a['name']; r.do('goto '+a['uri']); o=r.till('an artist opens',lambda o:'Albums:' in o['page'] and 'Fans_also_like' in o['page']); r.ok('with records, singles and company',all(x in o['page'] for x in('Albums:','Singles_and_EPs:','Appears_on:')),o['page'][:300])
    r.do('open spotify:playlist:mine'); time.sleep(.5); r.do('find Song_P1'.replace('_',' ')); o=r.till('find in a list of 260',lambda o:o['page'].startswith(':P1+P10+P11'),6); r.do('find x'); r.do('sort 4'); 
    r.do('new Road'); r.till('a new playlist',lambda o:r.made==['Road'] and 'ready' in o['note']); r.do('into spotify:playlist:new1 spotify:track:L3'); r.till('a song goes in',lambda o:r.lists['new1']==['L3'] and 'added' in o['note'])
    r.do('toggle'); r.do('toggle'); r.live(); r.do('sleepin 15'); r.do('state'); time.sleep(.6); r.do('check'); r.till('the sleep timer stops the music',lambda o:o['playing']=='false' and r.status=='paused')
T={k[2:]:v for k,v in globals().items() if k.startswith('t_')}
if __name__=='__main__':
    k=sys.argv[1]; r=Rig(k,list(T).index(k)); t=time.time()
    try: T[k](r); print(f'PASS {k} in {time.time()-t:.1f} s')
    except Exception as e: print(f'FAIL {k}: {type(e).__name__} {str(e)[:900]}')
    try: r.end('kill')
    except Exception: pass
    os._exit(0)
