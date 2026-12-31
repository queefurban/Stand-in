"""Temporary fake game/libraries only; exercises real filesystem transactions and rig transfers."""
import copy, io, os, sys, pathlib, tempfile, unittest
from unittest.mock import patch
HERE=pathlib.Path(__file__).resolve().parent
sys.path.insert(0,str(HERE.parent/'engine'))
import install
from vrm_prep import Vrm
from test_rig_mapping import fixture
from test_preflight import glb


class InstallRecovery(unittest.TestCase):
    def setUp(self):
        t=tempfile.TemporaryDirectory(prefix='standin-txn-test-');self.addCleanup(t.cleanup)
        self.base=pathlib.Path(t.name);self.mods=self.base/'mock'/'mods';self.mods.mkdir(parents=True)
        self.models=self.mods/'models';self.models.mkdir();self.build=self.base/'build';self.build.mkdir()
        self.toml=self.mods/install.TOML;self.raw=b'\xef\xbb\xbf[mod]\r\n  to = "glb:previous.glb"  # keep me\r\njason_to = "glb:other.glb"\r\nflag = true\r\n[another]\r\nto = "unchanged"\r\n'
        self.toml.write_bytes(self.raw)
        for n in ('previous.glb','other.glb'): (self.models/n).write_bytes(n.encode())
        for n in ('model.glb','model.tex','model_n.tex'): (self.build/n).write_bytes(n.encode())
        self.rec=self.base/'rec.json';self.inst=install.Installer(str(self.mods.parent),str(self.rec),running=lambda:[])
        # An actual pre-existing record for the other character must survive every path.
        self.before=[{'game':str(self.mods.parent),'target':'jason','avatar':'old','value':'glb:other.glb','before':'none.glb','files':{}}]
        self.inst._save(self.before);self.oldr=self.rec.read_bytes()
    def go(self):return self.inst.install(str(self.build),'lucia','sample','avatar')
    def clean(self):
        self.assertEqual(self.rec.read_bytes(),self.oldr)
        self.assertEqual({p.name:p.read_bytes() for p in self.models.iterdir()},{n:n.encode() for n in ('previous.glb','other.glb')})
        self.assertEqual(list(self.mods.glob('.standin-toml-*.tmp')),[])
    def test_durable_record_precedes_only_config_switch_and_undo_is_exact(self):
        real=self.inst._save;seen=[]
        def write(items):
            self.assertEqual(self.toml.read_bytes(),self.raw,'No ledger write may occur after game configuration is committed')
            self.assertEqual(pathlib.Path(items[-1]['backup']).read_bytes(),self.raw)
            seen.append(copy.deepcopy(items))
            real(items)
        with patch.object(self.inst,'_save',write):out=self.go()
        self.assertEqual(len(seen),1)
        self.assertEqual(self.toml.read_bytes(),self.raw.replace(b'glb:previous.glb',('glb:'+out['file']).encode()))
        self.assertTrue((self.models/out['file']).is_file())
        self.assertEqual(self.inst._all()[0],self.before[0])
        self.inst.undo('lucia');self.assertEqual(self.toml.read_bytes(),self.raw);self.clean()
    def test_full_or_denied_library_never_switches(self):
        with patch.object(self.inst,'_save',side_effect=OSError('simulated ENOSPC')), self.assertRaises(install.InstallError):self.go()
        self.assertEqual(self.toml.read_bytes(),self.raw);self.clean()
    def test_actual_record_swap_failure_on_disk_preserves_config(self):
        replace=os.replace
        def fail(src,dst,*args,**kwargs):
            if pathlib.Path(dst)==self.rec:raise PermissionError('simulated locked library record')
            return replace(src,dst,*args,**kwargs)
        with patch.object(install.os,'replace',fail),self.assertRaises(install.InstallError):self.go()
        self.assertEqual(self.toml.read_bytes(),self.raw);self.clean()
    def test_game_config_swap_failure_preserves_record_and_previous_assets(self):
        replace=os.replace
        def fail(src,dst,*args,**kwargs):
            if pathlib.Path(dst)==self.toml:raise PermissionError('simulated config lock')
            return replace(src,dst,*args,**kwargs)
        with patch.object(install.os,'replace',fail),self.assertRaises(install.InstallError):self.go()
        self.assertEqual(self.toml.read_bytes(),self.raw);self.clean()
    def test_concurrent_unrelated_edit_kept_byte_exact(self):
        persist=self.inst._save;n=0;external=self.raw.replace(b'flag = true',b'flag = false # external')
        def now(items):
            nonlocal n
            n+=1;persist(items)
            if n==1:self.toml.write_bytes(external)
        with patch.object(self.inst,'_save',now),self.assertRaisesRegex(install.InstallError,'changed during'):self.go()
        self.assertEqual(self.toml.read_bytes(),external);self.clean()
    def test_other_slot_selected_prepared_files_keep_them(self):
        persist=self.inst._save
        def now(items):
            persist(items);self.toml.write_bytes(self.raw.replace(b'glb:other.glb',items[-1]['value'].encode()))
        with patch.object(self.inst,'_save',now), self.assertRaisesRegex(install.InstallError,'may now be selected'):self.go()
        self.assertEqual(install._line(self.toml.read_bytes(),'to')[2],'glb:previous.glb')
        self.assertTrue((self.models/install._line(self.toml.read_bytes(),'jason_to')[2].split(':')[-1]).is_file())
        self.assertEqual(len(self.inst._all()),2)
    def test_process_recheck_after_library_write(self):
        persisted=self.inst._save
        def write(items):persisted(items);self.inst.running=lambda:['fakegame.exe']
        with patch.object(self.inst,'_save',write),self.assertRaisesRegex(install.InstallError,'Close the game'):self.go()
        self.assertEqual(self.toml.read_bytes(),self.raw);self.clean()


class SpringIdentity(unittest.TestCase):
    def setUp(self):
        t=tempfile.TemporaryDirectory(prefix='standin-joint-research-');self.addCleanup(t.cleanup)
        self.path=pathlib.Path(t.name);self.j,self.b,_,self.jaw=fixture()
    def branch(self,tag,x,suffix='',parent=None):
        j=self.j;n=len(j['nodes']);j['nodes'][self.jaw if parent is None else parent].setdefault('children',[]).append(n)
        j['nodes'] += [{'name':tag,'translation':[x,0,0],'children':[n+1]},{'name':'fur01'+suffix,'children':[n+2]},{'name':'fur02'+suffix,'translation':[0,.1,0]}]
        j['skins'][0]['joints'].extend([n,n+1,n+2]);return n+1
    def object(self,j,label,roots):
        j=copy.deepcopy(j);j['extensions']['VRMC_springBone']={'specVersion':'1.0','springs':[{'name':f'fur{i}','joints':[{'node':r},{'node':r+1}]} for i,r in enumerate(roots)]}
        p=self.path/(label+'.vrm');p.write_bytes(glb(j,self.b));return Vrm(p)
    def test_repeated_names_distinct_positions_and_coincident_paths(self):
        L=self.branch('left mount',.1);R=self.branch('right mount',-.1)
        for x in (-.1,.1):
            with self.subTest(x=x):
                self.j['nodes'][R-1]['translation'][0]=x
                donor=self.object(self.j,'a',[L]);dest=self.object(self.j,'b',[R])
                self.assertEqual(dest.borrow_springs(donor),1)
                self.assertEqual([c['joints'][0]['node'] for c in dest.springs],[R,L])
    def test_unresolved_identical_or_missing_joint_refuses_instead_of_truncating(self):
        L=self.branch('mirror',.1);R=self.branch('mirror',.1)
        donor=self.object(self.j,'a',[L]);dest=self.object(self.j,'b',[R])
        was=copy.deepcopy(dest.springs);cols=copy.deepcopy(dest.colliders)
        self.assertEqual(dest.borrow_springs(donor),0);self.assertEqual(dest.springs,was);self.assertEqual(dest.colliders,cols)
        self.j['nodes'][R-1]['translation'][0]=-.1
        donor=self.object(self.j,'source',[L])
        j=copy.deepcopy(self.j);j['nodes'][L+1]['name']='no corresponding tip'
        dest=self.object(j,'target',[R]);self.assertEqual(dest.borrow_springs(donor),0)
    def test_distinct_source_nodes_cannot_collapse_to_one_and_chain_must_be_continuous(self):
        L=self.branch('1',.1);R=self.branch('2',.1)
        donor=self.object(self.j,'a',[L,R]);j=copy.deepcopy(self.j);j['nodes'][R]['name']='different';j['nodes'][R+1]['name']='different_end'
        dest=self.object(j,'b',[]);self.assertEqual(dest.borrow_springs(donor),0)
        j=copy.deepcopy(self.j)
        j['nodes'][L]['children']=[];j['nodes'][L-1]['children'].append(L+1)
        donor=self.object(self.j,'c',[L]);dest=self.object(j,'d',[])
        self.assertEqual(dest.borrow_springs(donor),0)

if __name__=='__main__':unittest.main()

