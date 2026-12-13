"""Folder mods and composable binary edits. No game or project-specific catalog."""
import hashlib
import json
import os
from pathlib import Path
import stat
import tempfile
from mod_language import tr
import zipfile
import shutil
from contextlib import contextmanager


@contextmanager
def mod_source(path):
    path=Path(path).resolve(strict=True)
    if path.is_dir():
        yield path
        return
    with tempfile.TemporaryDirectory() as tmp, zipfile.ZipFile(path) as archive:
        folder=Path(tmp)/path.stem
        folder.mkdir()
        seen=set()
        items=archive.infolist()
        if len(items)>50000 or sum(i.file_size for i in items)>8*1024**3:
            raise ValueError(tr('Archive trop volumineuse.'))
        for i in items:
            rel=relative(i.filename.rstrip('/'))
            if rel.casefold() in seen or stat.S_ISLNK(i.external_attr>>16):
                raise ValueError(tr('Lien ou chemin dupliqué dans le ZIP : ')+rel)
            seen.add(rel.casefold())
            p=folder/rel
            if i.is_dir():p.mkdir(parents=True,exist_ok=True);continue
            p.parent.mkdir(parents=True,exist_ok=True)
            with archive.open(i) as src,p.open('xb') as dst:shutil.copyfileobj(src,dst)
        children=list(folder.iterdir())
        if len(children)==1 and children[0].is_dir() and children[0].name.lower() not in ('res','files') and (
                children[0].name.casefold()==path.stem.casefold() or
                any((children[0]/n).exists() for n in ('res','files','powerbattle-patch.json'))):
            folder=children[0]
        yield folder


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write(path,data):
    if data is None:
        path.unlink(missing_ok=True)
        return
    path.parent.mkdir(parents=True,exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent,delete=False) as f:
        tmp=Path(f.name)
    try:
        tmp.write_bytes(data)
        os.replace(tmp,path)
    finally:
        tmp.unlink(missing_ok=True)


def save(path,obj):
    write(path,json.dumps(obj,ensure_ascii=False,indent=2).encode())


def read_json(path,default):
    return json.loads(path.read_text('utf-8')) if path.exists() else default


def relative(name):
    parts=name.replace('\\','/').split('/')
    if any(not s or s in ('.','..') or s.endswith((' ','.')) or
           any(ord(c)<32 or c in ':*?"<>|' for c in s) or Path(s).is_reserved() for s in parts):
        raise ValueError(tr('Chemin invalide : {}').format(name))
    return '/'.join(parts)


def path_at(root,name):
    p=root/relative(name)
    if p.resolve()!=p or (p.exists() and not p.is_file()):
        raise ValueError(tr('Chemin lié ou non régulier : {}').format(p))
    return p


def current(p):
    return digest(p.read_bytes()) if p.exists() else None


def infer_payload(root,folder,paths):
    """Infer one shared destination from complete relative suffixes, not filenames."""
    docs={'.txt','.pdf','.md','.nfo'}
    assets=[p for p in paths if p.suffix.lower() not in docs]
    res=root/'res'
    if not assets or not res.is_dir():return folder,'',paths
    base=folder
    while all(p.relative_to(base).parts[0].casefold()==base.name.casefold()
              and len(p.relative_to(base).parts)>1 for p in assets):
        base=base/assets[0].relative_to(base).parts[0]
    rels=[p.relative_to(base) for p in assets]
    if any(len(r.parts)==1 or r.parts[0].lower()=='res' or (root/r.parts[0]).exists() for r in rels):
        return (base,'',assets) if base!=folder else (folder,'',paths)
    first=rels[0].parts[0]
    candidates=set()
    for sub in (res,*res.rglob('*')):
        if sub.name.casefold()!=first.casefold() or not sub.is_dir():continue
        prefix=sub.parent
        if all((prefix/r).is_file() for r in rels):
            candidates.add(prefix.relative_to(root).as_posix())
    if len(candidates)==1:return base,candidates.pop()+'/',assets
    if candidates or base!=folder or any((res/r.parts[0]).is_dir() or
            (res/'MODEL'/r.parts[0]).is_dir() for r in rels):
        return base,None,assets
    return folder,'',paths


def resolve_pairs(mods, selected):
    pairs = []
    uses = {}
    for owner in selected:
        for path, patch in mods[owner]['patches'].items():
            recipes = patch.get('paired', {})
            if not recipes:
                continue
            for other in selected:
                peer = mods[other]['patches'].get(path)
                if owner == other or peer is None or peer['base_sha256'] != patch['base_sha256']:
                    continue
                linked = recipes.get(peer['result_sha256'])
                if linked is None or linked['base_sha256'] != patch['base_sha256'] or linked.get('paired'):
                    continue
                pairs.append((owner, other, path, linked))
                for member in (owner, other):
                    key = (member, path)
                    uses[key] = uses.get(key, 0) + 1
    effective = dict(mods)
    for owner, other, path, linked in pairs:
        if uses[owner, path] == uses[other, path] == 1:
            for name in (owner, other):
                effective[name] = {**effective[name], 'patches': dict(effective[name]['patches'])}
            effective[owner]['patches'][path] = linked
            del effective[other]['patches'][path]
    return effective


def conflicts(mods,selected):
    return conflicts_resolved(resolve_pairs(mods, selected), selected)


def conflicts_resolved(mods,selected):
    targets={}
    problems=[]
    for name in sorted(selected):
        for category in ('files','patches'):
            for rel,value in mods[name][category].items():
                seen=targets.setdefault(rel,[])
                for other,kind,prior in seen:
                    clash=kind!=category
                    if not clash and kind=='files':clash=value!=prior
                    if not clash and kind=='patches':
                        clash=(prior['base_sha256']!=value['base_sha256'] or
                               any(a<b+len(y)//2 and b<a+len(x)//2 for a,x in prior['writes'] for b,y in value['writes']))
                    if clash:problems.append(f'{rel} : {other} / {name}')
                seen.append((name,category,value))
    return problems


def checked_writes(src, spec, rel):
    single = bytearray(src)
    writes = []
    for offset, text in spec['writes']:
        data = bytes.fromhex(text)
        end = offset + len(data)
        if not data or not 0 <= offset <= len(src) or any(
                start < end and offset < start + len(previous) for start, previous in writes):
            raise ValueError(tr('Patch invalide : ') + rel)
        writes.append((offset, data))
        single[offset:end] = data
    if digest(single) != spec['result_sha256']:
        raise ValueError(tr('Patch invalide : ') + rel)
    return writes


class Manager:
    def __init__(self,home,root):
        self.home=Path(home).resolve()
        self.root=Path(root).resolve(strict=True)
        if not self.root.is_dir() or self.home.is_relative_to(self.root) or self.root.is_relative_to(self.home):
            raise ValueError(tr('Choisir un dossier de jeu distinct de la bibliothèque.'))
        key=digest(os.path.normcase(str(self.root)).encode())
        self.db=self.home/'installations'/key
        self.statefile=self.db/'state.json'
        self.journal=self.db/'pending.json'
        self.state=read_json(self.statefile,{'root':str(self.root),'mods':{},'base':{},'last':{},'active':[]})
        if self.journal.exists():
            self.recover()

    def store(self,data):
        h=digest(data)
        p=self.home/'objects'/h
        if not p.exists():write(p,data)
        return h

    def data(self,h):
        if h is None:return None
        data=(self.home/'objects'/h).read_bytes()
        if digest(data)!=h:raise ValueError(tr('Sauvegarde endommagée : ')+h)
        return data

    def recover(self):
        j=read_json(self.journal,None)
        if self.state.get('transaction')!=j['id']:
            for rel,(old,new) in j['changes'].items():
                if current(path_at(self.root,rel)) not in (old,new):
                    raise ValueError(tr('Restauration interrompue : modification externe de {}. Sauvegardes : {}').format(rel,self.db))
            for rel,(old,new) in j['changes'].items():
                p=path_at(self.root,rel)
                if current(p)!=old:write(p,self.data(old))
        self.journal.unlink()

    def preview(self,folder,destination=None):
        folder=Path(folder).resolve(strict=True)
        if (folder.is_relative_to(self.root) or self.root.is_relative_to(folder) or
            folder.is_relative_to(self.home) or self.home.is_relative_to(folder)):
            raise ValueError(tr('Le mod doit être dans un dossier séparé du jeu et des sauvegardes.'))
        name=folder.name
        files={}
        patches={}
        # Root README / artwork are not installed when an explicit files/ payload is used.
        payload=folder/'files' if (folder/'files').is_dir() else folder
        paths=[]
        for p in payload.rglob('*'):
            if p.resolve()!=p or p.stat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
                raise ValueError(tr('Lien non pris en charge : {}').format(p))
            if not p.is_file() or p==folder/'powerbattle-patch.json':continue
            paths.append(p)
        prefix=''
        if payload==folder and not (folder/'powerbattle-patch.json').exists():
            payload,prefix,paths=infer_payload(self.root,folder,paths)
        if destination is not None:prefix=relative(destination)+'/' if destination else ''
        if prefix is None:raise ValueError(tr('Destination ambiguë : choisir le dossier cible dans le jeu.'))
        for p in paths:
            rel=relative(prefix+p.relative_to(payload).as_posix()).lower()
            path_at(self.root,rel)
            files[rel]=self.store(p.read_bytes())
        manifest=folder/'powerbattle-patch.json'
        if manifest.exists():
            spec=read_json(manifest,{})
            if spec.get('format')!=1:raise ValueError(tr('Format de patch inconnu'))
            for rel,patch in spec['targets'].items():
                rel=relative(prefix+rel).lower()
                path_at(self.root,rel)
                if rel in files or rel in patches:raise ValueError(tr('Cible en double : ')+rel)
                patches[rel]=patch
        if not files and not patches:raise ValueError(tr('Dossier de mod vide.'))
        return name,{'files':files,'patches':patches},prefix

    def register(self,name,spec,update=False):
        if update and name not in self.state['mods']:raise ValueError(tr('Mod inconnu'))
        if not update and any(n.casefold()==name.casefold() for n in self.state['mods']):
            raise ValueError(tr('Ce nom existe déjà. Utiliser Mettre à jour.'))
        mods={**self.state['mods'],name:spec}
        if name in self.state['active']:
            self.apply(self.state['active'],mods)
            return name
        state={**self.state,'mods':mods}
        save(self.statefile,state)
        self.state=state
        return name

    def add(self,folder):
        name,spec,_=self.preview(folder)
        return self.register(name,spec)

    def watch(self,parent):
        parent=Path(parent).resolve(strict=True)
        if not parent.is_dir() or any(parent.is_relative_to(p) or p.is_relative_to(parent)
                                      for p in (self.root,self.home)):
            raise ValueError(tr('Choisir un répertoire de mods séparé du jeu et des sauvegardes.'))
        path=self.db/'repositories.json'
        repositories=read_json(path,{})
        if str(parent) not in repositories:
            repositories[str(parent)]=[]
            save(path,repositories)

    def scan_repositories(self):
        """Register new immediate children, never activate or overwrite an existing mod."""
        path=self.db/'repositories.json'
        repositories=read_json(path,{})
        added=[];errors=[]
        known={n.casefold() for n in self.state['mods']}
        for dirname,seen in repositories.items():
            try:children=sorted(Path(dirname).iterdir())
            except OSError as exc:
                errors.append(str(exc));continue
            for p in children:
                if p.name.casefold() in seen or p.name.startswith('.'):continue
                try:
                    if p.stat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:continue
                    if not p.is_dir() and p.suffix.lower()!='.zip':continue
                    name=p.name if p.is_dir() else p.stem
                    if name.casefold() not in known:
                        with mod_source(p) as folder:
                            _,spec,_=self.preview(folder)
                        self.register(name,spec)
                        known.add(name.casefold())
                        added.append(name)
                    seen.append(p.name.casefold())
                    save(path,repositories)
                except (ValueError,OSError,KeyError,TypeError,RuntimeError,zipfile.BadZipFile) as exc:
                    errors.append(f'{p.name} : {exc}')
        return added,errors

    def remove(self,name):
        mods=dict(self.state['mods'])
        del mods[name]
        self.apply(set(self.state['active'])-{name},mods)

    def apply(self,selected,mods=None):
        import uuid
        selected=set(selected)
        if mods is None:mods=self.state['mods']
        if not selected<=mods.keys():raise ValueError(tr('Mod inconnu'))
        effective=resolve_pairs(mods,selected)
        issues=conflicts_resolved(effective,selected)
        if issues:raise ValueError(tr('Conflits — décocher un des mods :\n')+'\n'.join(issues))
        if read_json(self.statefile,self.state)!=self.state or self.journal.exists():
            raise ValueError(tr('État changé : rouvrir le gestionnaire.'))
        old=self.state
        base=dict(old['base'])
        full,patches={},{}
        owners={}
        for name in sorted(selected):
            for rel,h in mods[name]['files'].items():
                if rel in full and full[rel]!=h:raise ValueError(tr('Conflit : {} et {} remplacent {}. Décocher un des deux mods.').format(owners[rel][-1],name,rel))
                owners.setdefault(rel,[]).append(name)
                full[rel]=h
            for rel,spec in effective[name]['patches'].items():
                patches.setdefault(rel,[]).append(spec)
                owners.setdefault(rel,[]).append(name)
        for rel in full.keys() & patches.keys():raise ValueError(tr('Conflit sur {} : {}. Décocher un des mods.').format(rel,', '.join(owners[rel])))
        previous=set(old['last'])
        last={}
        changes={}
        for rel in sorted(previous|full.keys()|patches.keys()):
            p=path_at(self.root,rel)
            now=current(p)
            if rel in previous and now!=old['last'][rel]:raise ValueError(tr('Fichier modifié hors du gestionnaire : ')+rel)
            if rel not in previous:
                base[rel]=self.store(p.read_bytes()) if now else None
                if base[rel]!=now:raise ValueError(tr('Fichier en cours de modification : ')+rel)
            want=base[rel]
            if rel in full:want=full[rel]
            if rel in patches:
                if not want or any(s['base_sha256']!=want for s in patches[rel]):
                    raise ValueError(tr('Version incompatible ou déjà patchée : ')+rel)
                src=self.data(want)
                combined=bytearray(src)
                for name in selected:
                    source=mods[name]['patches'].get(rel)
                    if source is not None and source != effective[name]['patches'].get(rel):
                        checked_writes(src,source,rel)
                intervals=[]
                for spec in patches[rel]:
                    for offset,data in checked_writes(src,spec,rel):
                        end=offset+len(data)
                        if any(a<end and offset<b for a,b in intervals):
                            raise ValueError(tr('Patch incompatible sur {} : {}. Vérifier la sélection.').format(rel,', '.join(owners[rel])))
                        intervals.append((offset,end))
                        combined[offset:end]=data
                want=self.store(bytes(combined))
            if rel in full or rel in patches:last[rel]=want
            if want!=now:changes[rel]=[now,want]
        tx=uuid.uuid4().hex
        state={**old,'mods':mods,'base':base,'last':last,'active':sorted(selected),'transaction':tx}
        save(self.journal,{'id':tx,'changes':changes})
        try:
            for rel,(before,after) in changes.items():
                p=path_at(self.root,rel)
                if current(p)!=before:raise ValueError(tr('Fichier modifié : ')+rel)
                write(p,self.data(after))
                if current(p)!=after:raise ValueError(tr('Échec de vérification : ')+rel)
            save(self.statefile,state)
            self.state=state
        finally:
            self.recover()
        return len(changes)
