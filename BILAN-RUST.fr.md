# Battle Mod Manager — bilan de validation Windows

## Première release publique : 0.1.0

`Battle-Mod-Manager.exe` utilise le même profil que PowerBattle Mod Manager.
Les tests de fenêtre et de transition ont réussi sur ce binaire Windows x64.
SHA-256 : `e9e8fe295755f3992bb998c4658dd2595f3f474d78d71046cff29aabda751eaa`.

## Mise à jour de la barre d’outils

L’exécutable Windows x64 avec indicateur actif en vert a passé les tests de
fenêtre et de transition Python → Rust. SHA-256 :
`24f9d77e1e8c430bbf9f1112a6a8dab90a55bcbe7bb8c6a152bf7453a765ab5f`.

**Installer** et **Désinstaller** agissent uniquement sur les mods cochés.
Le test de fenêtre vérifie notamment qu’un conflit avec un mod actif non coché
bloque l’installation et qu’une désinstallation ne touche pas les mods inactifs
cochés en même temps. SHA-256 : `a65e396f86defddd4a804d5e9ac6c4c6f3bf77c32df66031cd09af060be4c2a0`.

Chaque ligne indique désormais si le mod est actif **dans le gestionnaire**.
Le test de fenêtre vérifie qu’un mod déjà copié à l’identique peut être activé
sans réécriture, reste actif après redémarrage, puis peut être désactivé sans
effacer le fichier préexistant. SHA-256 de cette version :
`6f7704f2a04f91ed9f7cc424e59f9ce8aebc9dc037e5d86af0d271ca43e16516`.

La version précédente indiquait **Installé** ou **Non installé**. Le test de
fenêtre vérifie que **Retirer de la liste…** demande une confirmation différente
selon cet état. SHA-256 de cette version :
`61986d6b121e2aa440bc399c30f50cd6612d49730cce6822e85faf1342d627e7`.

L’exécutable courant (`PowerBattle-Mod-Manager-Rust.exe`) regroupe dossier et ZIP
sous **Ajouter un mod…** et place **Ajouter un répertoire de mods…** en deuxième
position. Le test de la fenêtre a vérifié les deux imports, le suivi du répertoire,
la mise à jour et la restauration après cette modification.
Le test de fenêtre passe également après l’ajout de 12 points d’espace entre le
titre et la liste. SHA-256 : `8f328d16569742ccc555bf4712aa5456254c2c3f00961d371b695de27b879790`.

## Livraison locale initiale

- **Exécutable testé lors du portage initial, Windows x64** :
  `Releases/Gestionnaire de mods/PowerBattle-Mod-Manager-Rust.exe`
  depuis la racine de l’espace de travail (6 450 688 octets).
- **SHA-256** : `93c70d73423a375669c674ddb01423cb8b07eaf7299619bb5fa94d32859153f4`.
- **Repli Python** : `Releases/Gestionnaire de mods/PowerBattle-Mod-Manager.exe`,
  SHA-256 `e6e62392e25f0ec696eac06e4e887a49978144d29c38d78819d17c99ec080384`.
  Les deux exécutables sont distincts.

Compilation `release` avec Rust 1.93.1 et la cible `x86_64-pc-windows-msvc`.
Le runtime C est lié statiquement ; la table d’importation de l’exécutable
n’indique que des DLL système Windows, dont `opengl32.dll`. L’exécutable
Rust ne requiert ni Python ni Blender ni Rust à l’exécution.
Le dépôt prévu demeure `EnneiteG/PowerBattle-Mod-Manager` ; aucun dépôt
distant, envoi ou release publique n’a été créé.

## 1 — Moteur Rust

**12 tests Rust réussis, Clippy sans avertissement, 5 tests historiques Python
réussis.** Les tests Rust couvrent notamment les aperçus et remappages, les
conflits, le catalogue et le suivi par installation, les mises à jour
inactives et actives, les correctifs déclaratifs, les sauvegardes et la
restauration. Ils vérifient aussi le refus d’une archive invalide ou d’un
chemin non sûr, la détection des modifications externes, la récupération après
échec et les écritures atomiques avec des chemins Windows dépassant 260 caractères.
Ce dernier cas a été reproduit depuis la fenêtre puis corrigé sans changer
le format des chemins sauvegardés.

## 2 — Interface Rust FR/EN

**Parcours vérifiés depuis la fenêtre du binaire Windows** sur un profil vierge
et un jeu fictif : choix du jeu, changement de langue, import dossier et ZIP,
aperçu des ajouts et remplacements, remappage, confirmation et application
distinctes, conflit explicite avec application bloquée, mise à jour et retrait.
La désactivation et le retrait restaurent le fichier remplacé. Le suivi
détecte de nouveaux mods et les ajoute sans les activer ; la langue et le
dernier jeu persistent après redémarrage.

## 3 — Transition depuis Python

Les essais utilisent des profils neufs et des jeux fictifs, avec des chemins
absolus contenant des espaces et des accents. Le profil du joueur n’a pas été
copié ni ouvert.

| Vérification | Résultat |
|---|---|
| Profil créé par les actions de l’application Tk Python d’origine | Rust a retrouvé le dernier jeu, la langue, les deux sélections actives et le ZIP détecté mais inactif. |
| Mise à jour puis retrait d’un mod actif | Le fichier remplacé a retrouvé exactement ses octets d’origine. Le fichier ajouté a disparu. Le fichier du second mod et le fichier non géré sont restés intacts. L’ancien exécutable a été rouvert sur le même profil. |
| Arrêt forcé en cours d’écriture dans le moteur Python | Rust a annulé l’écriture partielle, conservé exactement l’état validé v1 et résorbé le journal. La mise à jour et le retrait ont ensuite réussi. |
| Arrêt forcé après validation côté Python | Rust a conservé la v2, résorbé le journal et permis le retrait. |
| Erreur d’écriture provoquée par un descripteur Windows | Rust a signalé l’échec de la mise à jour et restauré les fichiers v1. Après libération du fichier et redémarrage, la mise à jour a réussi. |
| Écriture externe hors gestionnaire | Rust a refusé la mise à jour et le retrait, sans modifier les octets externes ni l’état validé. |
| Autre version ouverte simultanément | Chaque exécutable a signalé que le gestionnaire était déjà ouvert lorsque l’autre détenait le verrou. La sonde Python a confirmé le verrou pendant l’ouverture de chaque version et sa libération à la fermeture. L’état et les fichiers sont restés identiques dans les deux sens. |

Les profils validés n’ont nécessité aucune migration. Pour repasser à Python,
fermer Rust puis lancer l’exécutable Python sur le même profil.

## Refaire les vérifications

Depuis la racine du dépôt, voir le [README français](README.fr.md)
pour la compilation et les [scénarios de transition](rust/compat/README.md)
pour les fixtures, la structure du profil et les comparaisons d’octets.
Placer les deux exécutables de distribution dans `dist/` pour ces commandes.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD '.test-tmp/rust-validation-engine'
cargo test --locked --manifest-path rust/engine/Cargo.toml
cargo clippy --locked --manifest-path rust/engine/Cargo.toml --all-targets -- -D warnings
py -3.11 -B -m unittest discover -s tests -v
$rust = (Resolve-Path 'dist/Battle-Mod-Manager.exe').Path
$python = (Resolve-Path 'dist/PowerBattle-Mod-Manager.exe').Path
powershell -NoProfile -File rust/compat/gui-smoke.ps1 $rust
powershell -NoProfile -File rust/compat/gui-transition.ps1 $rust $python
Get-FileHash $rust, $python
```

Portée : Windows 11 x64 (build 26300), jeu et mods synthétiques. Aucune
installation sur le jeu réel ni vérification sur un autre système. Le format
ZIP reste limité à 50 000 entrées et 8 Gio décompressés, comme en Python ;
Rust limite aussi le dictionnaire ZIP LZMA à 128 Mio.
