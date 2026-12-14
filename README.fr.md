# Battle Mod Manager

[English](README.md) · Français

Un gestionnaire de mods Windows par **EnneiteG** pour le remaster de 2025 de
*Star Wars Episode I: Jedi Power Battles*. Installez des mods depuis un dossier
ou un ZIP, changez de sélection et restaurez les fichiers remplacés. Il accepte
les mods créés par d’autres joueurs comme ceux que vous exportez avec
[BMDBattle](https://github.com/EnneiteG/BMDBattle), l’extension Blender pour
modifier les modèles du jeu.

## Lancer le gestionnaire sous Windows

1. Téléchargez **`Battle-Mod-Manager.exe`** depuis les
   [releases GitHub](https://github.com/EnneiteG/Battle-Mod-Manager/releases), puis lancez-le.
   C’est un exécutable autonome pour Windows x64 :
   ni Python, ni Blender, ni Rust ne sont nécessaires à son utilisation.
2. Choisissez le **dossier d’installation du jeu**. Dans **Mods locaux**, cliquez sur **Ajouter un mod…**,
   choisissez son dossier ou son ZIP, puis vérifiez les destinations proposées. **Changer la cible…**
   permet de choisir un autre dossier à l’intérieur du jeu. Ajouter le mod à
   la liste ne l’installe pas encore.
3. Fermez le jeu, cochez les mods souhaités, puis cliquez sur
   **Installer**. La coche verte indique un mod actif, le cercle vide un mod inactif.
   En cas de conflit, le gestionnaire indique
   quels fichiers sont concernés.
4. Pour désinstaller un mod, cochez-le puis cliquez sur **Désinstaller**.
   Les mods non cochés gardent leur état actuel. Les
   fichiers remplacés retrouvent leur état précédent ; ceux ajoutés par le mod
   sont retirés. La corbeille retire le mod de votre bibliothèque. Si le
   mod est actif, il faut aussi confirmer sa désinstallation.
   Si ses fichiers étaient déjà présents à l’identique avant son activation, le
   gestionnaire n’a rien à réécrire et les laisse en place à la désactivation.

Pour un export BMDBattle, choisissez le dossier **qui contient** `res`, pas
`res` lui-même. Pour installer une nouvelle version, utilisez **Mettre à jour…**.
Si le mod est déjà actif, la confirmation applique la mise à jour immédiatement :
fermez d’abord le jeu.

**Ajouter un répertoire de mods…** ajoute à la liste les mods du dossier parent
choisi et continue à détecter les nouveaux dossiers et ZIP, sans les activer.
Dans **Mods locaux**, **Répertoires suivis** affiche les chemins de cette installation,
même si un dossier est inaccessible. Survolez un chemin pour le lire en entier,
cliquez sur **Copier** pour le récupérer ou sur le titre pour replier la liste.
La corbeille à côté de **Copier** arrête le suivi et retire de la liste les mods
inactifs de ce répertoire sans supprimer de fichiers ni
désinstaller de mods. Si vous ajoutez à nouveau ce répertoire, les mods retirés
de la liste seront redétectés sans être activés.

Le menu **Langue** permet de passer du français
à l’anglais. La langue, le dernier jeu, la bibliothèque de mods et les
sauvegardes sont conservés dans `%LOCALAPPDATA%\PowerBattle Mod Manager\`.

Si un fichier a été remplacé ou supprimé à la main, la désinstallation affiche
son chemin. **Conserver les modifications et désinstaller** laisse les fichiers
listés en l’état, désinstalle les autres fichiers et rend le mod inactif.
**Annuler** laisse le mod actif. Un fichier encore utilisé par un autre mod
actif reste protégé.

Au démarrage et avec **Actualiser la liste**, le gestionnaire relit les dossiers
et les ZIP des répertoires suivis. Les mises à jour des mods actifs et les changements
de source demandent confirmation. **Annuler** conserve les versions et les sources
actuelles. **Actualiser la liste** permet de revoir les propositions. Les nouveaux mods et les
mods inactifs ne sont pas installés. Si une source disparaît, le mod inactif est
retiré de la liste ; un mod actif reste désinstallable et porte la mention
**Attention**. Survolez-la pour afficher l’explication. Si le répertoire suivi
lui-même est inaccessible, ses entrées sont conservées.

Une confirmation signale les exécutables, bibliothèques et scripts locaux avant
installation. Seuls les téléchargements vérifiés du catalogue GitHub sont exemptés,
même si un mod local porte le même nom. Limites par import : 1 Gio de contenu,
50 000 entrées et 8 Mio pour le manifeste. Le gestionnaire vérifie l’espace libre
sous Windows avec une marge de 64 Mio.

Dans **Mods locaux**, **Nettoyer le stockage…** supprime uniquement les objets
inutilisés du cache commun. Les sauvegardes et mods des autres installations
sont conservés. Une restauration en attente bloque le nettoyage.

## Installer depuis le catalogue GitHub

1. L’onglet **GitHub** affiche au démarrage les packs de la branche `main` du [dépôt des mods](https://github.com/EnneiteG/Jedi-Power-Battles-Mods), même avant le choix du dossier du jeu. Git et GitHub CLI ne sont pas nécessaires.
2. Choisissez le dossier du jeu, puis cliquez sur **Télécharger…**. Le gestionnaire vérifie et conserve le mod sans modifier le jeu. Quand vous êtes prêt, fermez le jeu et cliquez sur **Installer** sur la ligne du mod.
3. Le mod reste dans **GitHub**, même hors ligne. **Désinstaller** conserve le téléchargement. La corbeille le retire de la bibliothèque et demande aussi de confirmer la désinstallation si le mod est actif. La fiche du catalogue reste disponible tant que le mod est publié.
4. **Actualiser le catalogue** recherche les mises à jour. Pour un mod actif, vérifiez les fichiers et confirmez avec **Appliquer la mise à jour**. **Voir en local** indique un mod local de même nom, qui ne sera pas écrasé.

Faites glisser les séparateurs de l’en-tête pour ajuster les colonnes. Un double-clic rétablit les largeurs par défaut. Survolez un nom tronqué pour le lire en entier.

Le catalogue public est accessible sans compte GitHub.

## Consulter la fiche d’un mod

Cliquez sur son nom dans **GitHub** ou **Mods locaux**. Le volet de droite est redimensionnable. Cliquez sur une image pour l’agrandir. Seule la case à cocher sélectionne le mod pour une installation ou une désinstallation.

À partir de la version 0.1.9, ajoutez `README.md` et éventuellement `README.fr.md` à la racine du dossier ou du ZIP, à côté de `res/` ou `files/`. Le gestionnaire lit la langue choisie, puis l’autre si nécessaire. Pour les mods locaux, gardez la source accessible. Les fiches du catalogue GitHub sont consultables avant téléchargement ; une copie intégrée des fiches connues sert de secours.

Le volet reconnaît les titres `#`, sous-titres `##`, listes `-` et images sur leurs propres lignes. Exemple : `![Salle du Conseil](previews/conseil.jpg)`. Placez jusqu’à quatre images PNG ou JPEG directement dans `previews/` (4 Mio par image, 4096 pixels par côté maximum). Les README (UTF-8, 128 Kio maximum) et `previews/` à la racine ne sont pas installés dans le jeu.

## Mettre à jour le gestionnaire

La version installée apparaît en bas à droite. Au lancement, le gestionnaire
vérifie en arrière-plan la dernière version stable publiée sur GitHub. Le bouton
**Vérifier les mises à jour**, à côté de **Langue**, permet de relancer la
vérification, même pour une version précédemment ignorée.

Si une version plus récente est disponible, choisissez **Mettre à jour et
redémarrer**, **Rappeler plus tard** (au prochain lancement) ou **Ignorer cette
version**. Après confirmation, le gestionnaire vérifie l’empreinte SHA-256 du
téléchargement, remplace son exécutable au même emplacement et redémarre.
Aucun installateur n’est nécessaire. Si le dossier n’est pas accessible en
écriture, ouvrez la page de la version et remplacez l’exécutable manuellement,
gestionnaire fermé. Le profil et les mods sont conservés.

## Passer d'une version à l'autre

Les exécutables Windows partagent le format de profil existant. Fermez l’un
avant de lancer l’autre. L’exécutable d’origine, **`PowerBattle-Mod-Manager.exe`**
est l’ancienne version Python. Elle peut aussi être lancée depuis les sources.
Les profils décrits dans le [bilan de validation](BILAN-RUST.fr.md) n’ont
nécessité aucune conversion.

## Construire, lancer et tester depuis les sources

Depuis la racine du dépôt dans PowerShell, utilisez la chaîne Rust
stable MSVC x64, les outils de compilation C++ de Visual Studio et un SDK
Windows. `rust-toolchain.toml` sélectionne Rust 1.99.1 via rustup. Le dossier cible
isole les résultats ; `crt-static` lie la bibliothèque d’exécution C à
l’exécutable.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD '.test-tmp/rust-gui-target'
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --locked --release --target x86_64-pc-windows-msvc --manifest-path rust/gui/Cargo.toml
$exe = Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc/release/Battle-Mod-Manager.exe'
& $exe
```

Dans un autre PowerShell, lancez les tests du moteur. Les scripts de fenêtre
demandent un bureau Windows interactif ; le script de transition demande
aussi Python 3.11 et Tkinter. Pour les scripts, `$exe` peut désigner le chemin
absolu de l’exécutable construit ou livré. Le test de transition facultatif
nécessite une copie de l’ancien exécutable Python `PowerBattle-Mod-Manager.exe` dans `dist/`.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD '.test-tmp/rust-validation-engine'
cargo test --locked --manifest-path rust/engine/Cargo.toml
$exe = (Resolve-Path '.test-tmp/rust-gui-target/x86_64-pc-windows-msvc/release/Battle-Mod-Manager.exe').Path
powershell -NoProfile -File rust/compat/gui-smoke.ps1 $exe
$reference = (Resolve-Path 'dist/PowerBattle-Mod-Manager.exe').Path
powershell -NoProfile -File rust/compat/gui-transition.ps1 $exe $reference
```

Les scripts créent des profils isolés et des dossiers de jeu fictifs.
Voir le [format de profil et les procédures d’essai](rust/compat/README.md).

### Contrôle des dépendances avant publication

Exécutez ces contrôles manuellement avant de créer le tag. Les vulnérabilités et les
versions retirées du registre font échouer le contrôle. Examinez également
les avertissements de maintenance, y compris ceux des autres plateformes.

```powershell
cargo install cargo-audit --version 0.23.0 --locked
cargo audit --deny yanked --file rust/engine/Cargo.lock
cargo audit --deny yanked --file rust/gui/Cargo.lock
```

### Référence Python

```powershell
py -3.11 -B tools/mod_app.py
py -3.11 -B -m unittest discover -s tests -v
```
