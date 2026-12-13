import sys
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'tools'))
import portable_mods as mods


class PortableTests(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=Path(tmp.name)
        self.game=self.root/'game'
        self.game.mkdir()
        self.manager=mods.Manager(self.root/'home',self.game)

    def pack(self,name,files):
        d=self.root/name
        for rel,data in files.items():
            p=d/rel;p.parent.mkdir(parents=True,exist_ok=True);p.write_bytes(data)
        self.manager.add(d)

    def test_conflict_and_external_change(self):
        self.pack('one',{'asset':b'1'})
        self.pack('two',{'asset':b'2'})
        with self.assertRaises(ValueError):self.manager.apply(['one','two'])
        self.assertFalse((self.game/'asset').exists())
        self.manager.apply(['one'])
        (self.game/'asset').write_bytes(b'edit')
        with self.assertRaises(ValueError):self.manager.apply([])
        self.assertEqual((self.game/'asset').read_bytes(),b'edit')

    def test_paired_patch_and_independent_removal(self):
        target = self.game / 'asset'
        target.write_bytes(b'AB')
        def patch_for(result):
            return {'base_sha256': mods.digest(b'AB'), 'result_sha256': mods.digest(result),
                    'writes': [[0, result.hex()]]}
        first, second = patch_for(b'XB'), patch_for(b'YZ')
        first['paired'] = {second['result_sha256']: patch_for(b'XZ')}
        for name, patch_spec in [('one', first), ('two', second)]:
            manifest = {'format': 1, 'targets': {'asset': patch_spec}}
            self.pack(name, {'powerbattle-patch.json': json.dumps(manifest).encode()})
        for names, result in [(['two'], b'YZ'), (['two','one'], b'XZ'), (['one'], b'XB'), ([], b'AB')]:
            self.manager.apply(names)
            self.assertEqual(target.read_bytes(), result)

    def test_rollback_and_reopen(self):
        (self.game/'old').write_bytes(b'personal')
        self.pack('pack',{'old':b'new','extra':b'bonus'})
        original=mods.write
        def fail(path,data):
            if path==self.game/'old' and data==b'new':raise OSError('write failed')
            original(path,data)
        with patch.object(mods,'write',fail),self.assertRaises(OSError):self.manager.apply(['pack'])
        self.assertFalse((self.game/'extra').exists())
        self.manager.apply(['pack'])
        other=mods.Manager(self.root/'home',self.game)
        self.assertEqual(other.state['active'],['pack'])
        other.apply([])
        self.assertEqual((self.game/'old').read_bytes(),b'personal')
        self.assertFalse((self.game/'extra').exists())

    def test_zip_preview_active_update_remove(self):
        old=self.game/'res'/'sound'/'sample'
        old.parent.mkdir(parents=True);old.write_bytes(b'original')
        archive=self.root/'download.zip'
        with zipfile.ZipFile(archive,'w') as z:z.writestr('wrapper/files/sample',b'v1')
        with mods.mod_source(archive) as folder:
            _,spec,_=self.manager.preview(folder,'res/sound')
            self.assertEqual(old.read_bytes(),b'original')
            self.manager.register('voice',spec)
        self.manager.apply(['voice'])
        self.assertEqual(old.read_bytes(),b'v1')
        with zipfile.ZipFile(archive,'w') as z:
            z.writestr('wrapper/res/sound/sample',b'v2');z.writestr('wrapper/res/sound/new',b'added')
        with mods.mod_source(archive) as folder:
            _,spec,_=self.manager.preview(folder)
            self.manager.register('voice',spec,update=True)
        self.assertEqual(old.read_bytes(),b'v2')
        self.manager.remove('voice')
        self.assertEqual(old.read_bytes(),b'original')
        self.assertFalse(old.with_name('new').exists())
        self.assertNotIn('voice',self.manager.state['mods'])

    def test_archive_escape(self):
        archive=self.root/'bad.zip'
        with zipfile.ZipFile(archive,'w') as z:z.writestr('../escaped',b'x')
        with self.assertRaises(ValueError),mods.mod_source(archive):pass

    def test_repository_discovery_and_persistence(self):
        repo=self.root/'downloads'
        (repo/'A'/'files').mkdir(parents=True)
        (repo/'A'/'files'/'one').write_bytes(b'a')
        self.manager.watch(repo)
        self.assertEqual(self.manager.scan_repositories(),(['A'],[]))
        self.assertFalse((self.game/'one').exists())
        self.manager.apply(['A'])
        with zipfile.ZipFile(repo/'B.zip','w') as z:z.writestr('two',b'b')
        reopened=mods.Manager(self.root/'home',self.game)
        self.assertEqual(reopened.scan_repositories(),(['B'],[]))
        self.assertEqual(reopened.state['active'],['A'])
        self.assertFalse((self.game/'two').exists())
        reopened.remove('B')
        self.assertEqual(reopened.scan_repositories(),([],[]))
