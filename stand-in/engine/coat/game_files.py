"""The few game files a fur coat is built from, read from the person's own game with viceRPF (MIT). Nothing of the game is shipped.
get(game folder, 'jason'|'lucia', cache folder, vicerpf.exe) -> cache folder with the decoded files and reference.txt. Reads only."""
import hashlib,os,re,subprocess,sys,tempfile
from pathlib import Path
VEST='giletlifevest_mr1_000_regular_c_full_ws20'
PIN={VEST:'b13a75e3c0dab421182d6ff563396c638a6d4814ffa5147df5f1e0e3f5029050',VEST+'+hi':'6eeb5e81a2a63fa52e8e672b85a22479a5c4966760e8e0a44cdeeaec200ac1c9',
 VEST+'+lo':'6de9fa3e86ceebdf11a9611b76bc1f2638fb2f657096379043418bebb1852794'}
BODY={'jason':['hand_mr1_000_nude_cull+hi','feet_mr1_000_nude_cull+hi','player_story000_01_head_mr1_cau_000_m+hi'],
 'lucia':['hand_fr1_000_nude_cull+hi','feet_fr1_000_nude_cull+hi','player_story000_00_head_fr1_lat_000_m+hi']}
PIN.update({'hand_fr1_000_nude_cull+hi':'9d662777b702116bc210de75c93999f591dcd4ebaf1fc1574a0fd965b48a49d6','feet_fr1_000_nude_cull+hi':'a162728836a34cdabc1cc82e371125087028597037d974089068d4fb1b3e7098',
 'player_story000_00_head_fr1_lat_000_m+hi':'f73440d0c7a2900ff606c97b40cda2d940adf43975a384f54e92ff833e5ca3c7'})
PIN.update({'hand_mr1_000_nude_cull+hi':'41d36db5afbd6c96fd30125aaa7e41973f21a187d260bb8a35e7b9348bd0c176','feet_mr1_000_nude_cull+hi':'286aee2d966c120f07cb6cc897eee0104b5013959ff46acf88da543adbd4e447',
 'player_story000_01_head_mr1_cau_000_m+hi':'55fddf7407c6243f220a9ddbdf7d814dbc449e17a81b4dd4e7113b8df80fbcda'})
sha=lambda b:hashlib.sha256(b).hexdigest()
class GameFiles(Exception):
    """The message is for the person."""
def archive(n):return 'metapeds_%s.rpf'%('g' if n.startswith('gilet') else 'hand' if n.startswith('hand') else 'f' if n.startswith('feet') else 'player')
def check(n,b):
    if sha(b)!=PIN[n]:raise GameFiles('The game file "%s" is another version than the one this was made for. Stand-In needs game version 1.0.2.1.'%n)
VIRT={VEST:4256,VEST+'+hi':3056,VEST+'+lo':2992,'hand_fr1_000_nude_cull+hi':4192,'feet_fr1_000_nude_cull+hi':3664,'player_story000_00_head_fr1_lat_000_m+hi':2432,
 'hand_mr1_000_nude_cull+hi':4176,'feet_mr1_000_nude_cull+hi':3680,'player_story000_01_head_mr1_cau_000_m+hi':2432}
def ready(d,names):
    try:
        rows=dict((x.split()[0],x.split()[2]) for x in (d/'reference.txt').read_text().splitlines()[1:])
        return set(rows)==set(names) and all(rows[n]==PIN[n]==sha((d/(n+'.zdd')).read_bytes()) for n in names)
    except (OSError,IndexError):return False
def get(game,who,cache,tool):
    game,d,tool=Path(game),Path(cache)/who,Path(tool);names=[VEST,VEST+'+hi',VEST+'+lo']+BODY[who]
    if ready(d,names):return d
    packs=game/'packs.rpf'
    if not packs.is_file():raise GameFiles('There is no packs.rpf in this folder. Please pick the folder of the game itself.')
    if not tool.is_file():raise GameFiles('viceRPF is missing.')
    d.mkdir(parents=True,exist_ok=True);rows=[];before=packs.stat()
    with tempfile.TemporaryDirectory(prefix='standin-') as t:
        env={k:v for k,v in os.environ.items() if not k.upper().startswith('VICERPF')};env.update(TEMP=t,TMP=t,HOME=t,USERPROFILE=t,APPDATA=t,LOCALAPPDATA=t)
        for n in names:
            p=subprocess.run([str(tool),'cat','%s\\packs\\base\\models\\%s\\%s.zdd'%(packs,archive(n),n)],env=env,cwd=t,capture_output=True,timeout=120,creationflags=getattr(subprocess,'CREATE_NO_WINDOW',0))
            if p.returncode:raise GameFiles('viceRPF could not read "%s": %s'%(n,p.stderr.decode('utf-8','replace').strip()[-300:]))
            check(n,p.stdout);f=d/(n+'.zdd');q=f.with_suffix('.part');q.write_bytes(p.stdout);os.replace(q,f);rows.append('%s %d %s'%(n,VIRT[n],sha(p.stdout)))
    (d/'reference.txt').write_text('Modmee garment reference 1\n'+'\n'.join(rows)+'\n',encoding='ascii')
    after=packs.stat();assert (before.st_size,before.st_mtime_ns)==(after.st_size,after.st_mtime_ns)
    return d
if __name__=='__main__':print(get(*sys.argv[1:5]))
