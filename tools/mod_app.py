"""Windowed entry point. The library belongs to the Windows user, not the project."""
import os
from pathlib import Path
import tkinter as tk
from tkinter import ttk,filedialog,messagebox
from portable_mods import Manager,conflicts,mod_source,read_json,save
import mod_language
from mod_language import tr


def review(parent,manager,folder,name,update):
    dialog=tk.Toplevel(parent)
    dialog.title(tr('Aperçu des destinations — ')+name)
    dialog.transient(parent)
    result=[]
    spec=None
    summary=tk.StringVar()
    ttk.Label(dialog,textvariable=summary,wraplength=700).pack(anchor='w',padx=8,pady=5)
    area=ttk.Frame(dialog);area.pack(fill='both',expand=True)
    listing=tk.Listbox(area,width=95,height=16)
    scroll=ttk.Scrollbar(area,command=listing.yview)
    scroll.pack(side='right',fill='y')
    listing.configure(yscrollcommand=scroll.set)
    listing.pack(fill='both',expand=True)
    def refresh(destination=None):
        nonlocal spec
        listing.delete(0,'end');spec=None
        try:
            _,candidate,prefix=manager.preview(folder,destination)
            replaced=0
            for rel in sorted(candidate['files']):
                exists=(manager.root/rel).is_file();replaced+=exists
                listing.insert('end',tr('Remplacement' if exists else 'Ajout')+'   '+rel)
            for rel in candidate['patches']:listing.insert('end','Patch   '+rel)
            if update:
                old=manager.state['mods'][name]
                for rel in sorted((old['files'].keys()|old['patches'].keys())-
                                  (candidate['files'].keys()|candidate['patches'].keys())):
                    listing.insert('end',tr('Retiré de cette version   ')+rel)
            spec=candidate
            summary.set(tr('Cible : {}\n{} remplacement(s), {} ajout(s), {} patch(s).').format(manager.root/prefix,replaced,len(spec['files'])-replaced,len(spec['patches'])))
        except Exception as e:summary.set(str(e))
        ok.configure(state='normal' if spec else 'disabled')
    def choose():
        path=filedialog.askdirectory(parent=dialog,initialdir=manager.root,title=tr('Dossier cible dans le jeu'))
        if path:
            try:r=Path(path).resolve().relative_to(manager.root)
            except ValueError:messagebox.showerror(tr('Cible incorrecte'),tr('Choisir un dossier dans le jeu.'),parent=dialog);return
            refresh('' if r==Path('.') else r.as_posix())
    def accept():
        result.append(spec);dialog.destroy()
    buttons=ttk.Frame(dialog);buttons.pack(fill='x',pady=6)
    ttk.Button(buttons,text=tr('Changer la cible…'),command=choose).pack(side='left')
    ttk.Button(buttons,text=tr('Annuler'),command=dialog.destroy).pack(side='right')
    ok=ttk.Button(buttons,text=tr('Mettre à jour' if update else 'Ajouter à la liste'),command=accept)
    ok.pack(side='right')
    refresh();dialog.grab_set();parent.wait_window(dialog)
    return result[0] if result else None


def main():
    import msvcrt
    home=Path(os.environ['LOCALAPPDATA'])/'PowerBattle Mod Manager'
    home.mkdir(parents=True,exist_ok=True)
    prefs=home/'preferences.json'
    mod_language.language='fr' if read_json(prefs,{}).get('language')=='fr' else 'en'
    win=tk.Tk()
    win.title(tr('PowerBattle — Gestionnaire de mods'))
    guard=(home/'app.lock').open('a+b')
    try:msvcrt.locking(guard.fileno(),msvcrt.LK_NBLCK,1)
    except OSError:
        messagebox.showinfo('PowerBattle',tr('Le gestionnaire est déjà ouvert.'));win.destroy();return
    panel=ttk.Frame(win,padding=16)
    panel.pack(fill='both',expand=True)
    label=tk.StringVar(value=tr('Aucun dossier de jeu sélectionné.'))
    status=tk.StringVar(value=tr('Choisir le dossier du jeu, puis ajouter un dossier de mod.'))
    manager=None
    boxes={}
    conflict_text=tk.StringVar()
    def selection_changed():
        issues=conflicts(manager.state['mods'],[k for k,v in boxes.items() if v.get()]) if manager else []
        conflict_text.set((tr('Décocher un des deux mods :\n')+'\n'.join(issues[:4])+
                          (tr('\n… et {} autre(s) fichier(s)').format(len(issues)-4) if len(issues)>4 else '')) if issues else '')
        applybtn.configure(state='normal' if boxes and not issues else 'disabled')
    def redraw():
        for w in mods.winfo_children():w.destroy()
        boxes.clear()
        if manager:
            for name in manager.state['mods']:
                value=boxes[name]=tk.BooleanVar(value=name in manager.state['active'])
                value.trace_add('write',lambda *_:selection_changed())
                row=ttk.Frame(mods);row.pack(fill='x')
                ttk.Checkbutton(row,text=name,variable=value).pack(side='left')
                ttk.Button(row,text=tr('Retirer'),command=lambda n=name:remove(n)).pack(side='right')
                ttk.Button(row,text=tr('Mettre à jour…'),command=lambda n=name:add(update=n)).pack(side='right')
            if not boxes:ttk.Label(mods,text=tr('Aucun mod ajouté.')).pack(anchor='w')
        addbtn.configure(state='normal' if manager else 'disabled')
        zipbtn.configure(state='normal' if manager else 'disabled')
        watchbtn.configure(state='normal' if manager else 'disabled')
        selection_changed()
    def open_game(p=None):
        nonlocal manager
        p=p or filedialog.askdirectory(title=tr('Dossier racine du jeu'))
        if not p:return
        try:
            manager=Manager(home,p)
            label.set(str(manager.root))
            save(home/'last-game.json',str(manager.root))
            status.set(tr('Les cases indiquent les mods activés par ce gestionnaire.'))
            redraw()
        except Exception as e:messagebox.showerror(tr('Ouverture impossible'),str(e))
    def remove(name):
        if not messagebox.askyesno(tr('Retirer le mod'),tr('Retirer « {} » de la liste et le désinstaller s’il est actif ?').format(name)):return
        try:
            pending={k:v.get() for k,v in boxes.items()}
            manager.remove(name);redraw()
            for k in boxes:boxes[k].set(pending[k])
            status.set(tr('Mod retiré.'))
        except Exception as e:messagebox.showerror(tr('Retrait impossible'),str(e))
    def add(zipped=False,update=None):
        if update:
            zipped=messagebox.askyesnocancel(tr('Nouvelle version'),tr('Charger un ZIP ?\nOui : archive ZIP. Non : dossier.'))
            if zipped is None:return
        p=(filedialog.askopenfilename(title=tr('Mod au format ZIP'),filetypes=[(tr('Archives ZIP'),'*.zip')]) if zipped
           else filedialog.askdirectory(title=tr('Mod : choisir le dossier qui porte son nom')))
        if not p:return
        try:
            active={k for k,v in boxes.items() if v.get()}
            with mod_source(p) as folder:
                name=update or (Path(p).stem if zipped else folder.name)
                spec=review(win,manager,folder,name,bool(update))
                if spec is None:return
                manager.register(name,spec,update=bool(update))
            redraw()
            for k in active:boxes[k].set(True)
            status.set(tr('Mod mis à jour.' if update else 'Mod ajouté. Cocher sa case puis appliquer pour l’installer.'))
        except Exception as e:messagebox.showerror(tr('Ajout impossible'),str(e))
    def apply():
        try:
            n=manager.apply({k for k,v in boxes.items() if v.get()})
            status.set(tr('Sélection appliquée : {} fichier(s) modifié(s).').format(n))
        except Exception as e:messagebox.showerror(tr('Application impossible'),str(e))
    def scan():
        if manager:
            pending={k:v.get() for k,v in boxes.items()}
            added,errors=manager.scan_repositories()
            if added:
                redraw()
                for k,v in pending.items():boxes[k].set(v)
            if added or errors:
                status.set((tr('Ajoutés : ')+', '.join(added)+'. ' if added else '')+
                           (errors[0] if errors else tr('Aucun mod installé automatiquement.')))
    def watch():
        p=filedialog.askdirectory(title=tr('Répertoire parent contenant les mods'))
        if p:
            try:
                manager.watch(p);status.set(tr('Répertoire suivi : ')+p);scan()
            except Exception as e:messagebox.showerror(tr('Répertoire non ajouté'),str(e))
    def periodic_scan():
        try:
            if not win.grab_current():scan()
        except Exception as e:status.set(str(e))
        finally:win.after(5000,periodic_scan)
    def set_language(code):
        save(prefs,{'language':code})
        mod_language.language=code
        menu.entryconfigure(0,label=tr('Langue'))
        pending={k:v.get() for k,v in boxes.items()}
        win.title(tr('PowerBattle — Gestionnaire de mods'))
        for w,key in fixed:w.configure(text=tr(key))
        if not manager:label.set(tr('Aucun dossier de jeu sélectionné.'))
        status.set('')
        redraw()
        for k,v in pending.items():boxes[k].set(v)
    header=ttk.Frame(panel);header.pack(fill='x')
    gear=ttk.Menubutton(header,text='⚙',width=3)
    menu=tk.Menu(gear,tearoff=False)
    lang=tk.StringVar(value=mod_language.language)
    menu.add_command(label=tr('Langue'),state='disabled')
    for code,text in [('en','English'),('fr','Français')]:
        menu.add_radiobutton(label=text,variable=lang,value=code,command=lambda c=code:set_language(c))
    gear.configure(menu=menu)
    gear.pack(side='right')
    ttk.Label(header,textvariable=label,wraplength=530).pack(side='left')
    gamebtn=ttk.Button(panel,text='Choisir le dossier du jeu…',command=open_game)
    gamebtn.pack(anchor='w',pady=5)
    watchbtn=ttk.Button(panel,text='Ajouter un répertoire de mods…',command=watch)
    watchbtn.pack(anchor='w')
    addbtn=ttk.Button(panel,text='Ajouter un dossier de mod…',command=add)
    addbtn.pack(anchor='w')
    zipbtn=ttk.Button(panel,text='Ajouter un ZIP…',command=lambda:add(True))
    zipbtn.pack(anchor='w')
    mods=ttk.LabelFrame(panel,text='Mods de cette installation',padding=8)
    mods.pack(fill='both',expand=True,pady=8)
    ttk.Label(panel,textvariable=conflict_text,foreground='firebrick',wraplength=600).pack(anchor='w')
    hint=ttk.Label(panel,text='Fermer le jeu avant application. Décocher restaure les fichiers de départ.')
    hint.pack(anchor='w')
    applybtn=ttk.Button(panel,text='Appliquer la sélection',command=apply)
    applybtn.pack(fill='x',pady=5)
    ttk.Label(panel,textvariable=status,wraplength=530).pack(anchor='w')
    fixed=[(w,w.cget('text')) for w in (gamebtn,watchbtn,addbtn,zipbtn,mods,hint,applybtn)]
    for w,key in fixed:w.configure(text=tr(key))
    redraw()
    previous=read_json(home/'last-game.json',None)
    if previous and Path(previous).is_dir():open_game(previous)
    win.after(300,periodic_scan)
    win.mainloop()


if __name__=='__main__':main()
