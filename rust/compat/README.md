# Essais de transition Python → Rust (Windows)

Les profils sont de véritables profils Python, avec des fichiers synthétiques
et un jeu fictif. `new app` fait créer le profil et installer les mods par les
actions de l’application Tk d’origine (`tools/mod_app.py`), en pilotant ses
boutons et en fournissant des réponses aux sélecteurs de dossiers. `new seed`,
`new interrupted` et `new committed` passent directement par son moteur
`tools/portable_mods.py`, avec la même sérialisation du dernier jeu et de la
langue. Le profil existant du joueur n’est pas lu. Chaque `new` crée un espace
distinct dans `rust/compat/.runs/`. Garder
les dossiers à leur emplacement : les chemins absolus font partie du format.
`launch` transmet au seul processus enfant un `LOCALAPPDATA`, un `TMP` et un
`TEMP` isolés et contrôle le chemin du jeu et du dossier suivi avant de lancer
l’exécutable. Utiliser uniquement les dossiers de test générés par ce script.

Depuis la racine du dépôt, après avoir enregistré les exécutables Rust et Python
à tester dans `dist/`, lancer les scripts sur un bureau Windows interactif :

```powershell
$rust = (Resolve-Path 'dist/Battle-Mod-Manager.exe').Path
$python = (Resolve-Path 'dist/PowerBattle-Mod-Manager.exe').Path
powershell -NoProfile -File rust/compat/gui-smoke.ps1 $rust
powershell -NoProfile -File rust/compat/gui-transition.ps1 $rust $python
```

Le premier vérifie les parcours ordinaires depuis un profil vide. Le second
vérifie la transition et relance également l’ancien exécutable. Le
[bilan de livraison](../../BILAN-RUST.fr.md) identifie le binaire testé et
les limites de l’essai. Les étapes ci-dessous permettent de refaire chaque
scénario séparément.

## Contrat observé dans les sources Python

| Fichier sous `%LOCALAPPDATA%\PowerBattle Mod Manager\` | Contenu |
|---|---|
| `preferences.json` | Objet avec `language` (`fr` ou `en`). |
| `last-game.json` | Chaîne JSON du chemin absolu résolu de la dernière installation. |
| `installations/<clé>/state.json` | `root` absolu, `mods` (mod → `files` et `patches`), `active` (noms triés), `base` (SHA-256 d’origine ou `null`), `last` (SHA-256 attendu pour les cibles actives), `transaction` (identifiant du dernier état validé). La clé est le SHA-256 de `os.path.normcase(str(root.resolve())).encode("utf-8")` ; sous Windows, le chemin comporte des `\` et le calcul ignore la casse. Ne pas inclure un préfixe Win32 ajouté par une API de canonicalisation. |
| `installations/<clé>/repositories.json` | Objet associant chaque répertoire parent suivi (chemin absolu) aux noms d’entrées déjà vus, comparés avec `casefold()` ; un nom d’archive inclut `.zip`. |
| `objects/<sha256>` | Octets exacts des fichiers de mod, des originaux sauvegardés et des résultats de patch référencés par l’état ou le journal. Le ZIP d’origine n’est pas recopié dans le profil : Python l’extrait dans un espace temporaire et range la charge utile par empreinte. |
| `installations/<clé>/pending.json` | `{"id": "<transaction>", "changes": {"chemin/relatif": ["sha256_avant", "sha256_après"]}}` ; chaque empreinte peut être `null` pour un fichier absent. Si `state.transaction != pending.id`, vérifier d’abord que chaque fichier est dans l’un des deux états attendus, puis restaurer l’état « avant ». Si les identifiants sont égaux, l’état « après » a été validé ; le journal seul doit disparaître. |
| `app.lock` | Fichier ouvert en `a+b` par l’interface Python ; verrou Windows non bloquant d’un octet à la position courante (octet zéro si le fichier est vide comme prévu). Il est tenu pendant la vie du processus ; la présence du fichier seul ne prouve rien. |

`jeu fictif É` exerce les espaces, l’Unicode et la canonicalisation Windows. Au
départ, `Primary` (v1) et `Survivor` sont actifs. `Detected`, issu du ZIP du dossier
suivi `downloads`, est au catalogue et reste inactif. Les objets des trois mods
et l’original sauvegardé sont vérifiés par empreinte et par comparaison binaire.

| Fichier (relatif au jeu) | Avant l’installation Python | Après v1 | Après mise à jour Rust | Après retrait de `Primary` |
|---|---|---|---|---|
| `res/replaced.bin` | `00 ff 42 61 73 65 0d 0a 80` | `ff` + `replacement-v1` + `00` | `fe` + `replacement-v2` + `00` | exactement `00 ff 42 61 73 65 0d 0a 80` |
| `res/added.bin` | absent | `00` + `added-v1` + `ff` | `00` + `added-v2` + `fe` | absent |
| `res/other.bin` | absent | `80` + `other-mod` + `00` | identique | identique |
| `res/unmanaged.bin` | `00` + `unmanaged` + `fd` | identique | identique | identique |
| `res/watched.bin` | absent | absent | absent | absent |

## 1. Profil actif, mise à jour, restauration

Depuis la racine du dépôt, avec Python 3.11 (ou remplacer `py -3.11`
par `python` si cet interpréteur est déjà sélectionné) :

```powershell
$fixture = 'rust/compat/transition.py'
$rust = 'C:\chemin\vers\Battle-Mod-Manager.exe' # adapter au binaire à vérifier
$python = (Resolve-Path 'dist/PowerBattle-Mod-Manager.exe').Path
$run = py -3.11 -B $fixture new app
py -3.11 -B $fixture check $run seed
py -3.11 -B $fixture launch $run $rust
```

Le lancement attend la fermeture. Dans une deuxième console, reprendre `$fixture`
et `$run` (le chemin imprimé par `new`) pour contrôler l’état sans ouvrir d’autre
gestionnaire. Vérifier visuellement le français, le jeu `jeu fictif É` et les deux
mentions **Actif dans le gestionnaire**. Sur la ligne `Primary`, choisir **Mettre à jour…**, puis le
dossier `$run\update-payload`. Confirmer la mise à jour et exécuter
`py -3.11 -B $fixture check $run updated`. Retirer `Primary`, confirmer, puis
exécuter `py -3.11 -B $fixture check $run removed`. Ce contrôle exige entre autres
le retrait du catalogue, le retour exact de l’original et le maintien de
`Survivor` dans la sélection active. Après fermeture de Rust, ouvrir le même
profil avec `launch $run $python` pour contrôler aussi le retour vers Python.

## 2. Interruption Python, reprise Rust

```powershell
$run = py -3.11 -B $fixture new interrupted
py -3.11 -B $fixture check $run interrupted
py -3.11 -B $fixture launch $run $rust
py -3.11 -B $fixture check $run seed
```

Le processus enfant Python s’arrête par `os._exit(73)` après que le vrai moteur a
publié le journal et remplacé `added.bin`, mais avant `replaced.bin` et
`state.json`. Il contourne ainsi le `finally` Python qui ferait normalement la
restauration. Le contrôleur exige cet état partiel avant de lancer Rust. Au retour
à `seed`, le journal doit avoir disparu, `added.bin` doit être revenu à sa v1 et
les octets de `state.json` doivent être inchangés. Refaire la mise à jour puis le
retrait comme dans le scénario 1 pour vérifier que le profil récupéré reste
utilisable. Avec `new committed`, l’arrêt survient immédiatement après
l’écriture de `state.json` : contrôler `committed` avant Rust, puis `updated`
après fermeture. Les octets de v2 doivent alors être conservés.

## 3. Erreur d’écriture Rust et modification externe

Créer un profil `new seed` distinct. Dans une deuxième console, lancer
`py -3.11 -B $fixture block-write $run`. Le processus maintient ouvert
`replaced.bin` sans partage de suppression. Les lectures restent possibles, mais
Windows refuse son remplacement atomique ; `added.bin` précède cette cible lors
de l’application triée. Avec Rust, tenter la mise à jour de `Primary` vers
`$run\update-payload`. Il faut un échec visible, sans validation de la v2.
Fermer Rust, relâcher le fichier avec Entrée, relancer et fermer Rust, puis
exécuter `check $run seed`. Cette vérification exige les octets v1, l’état
validé inchangé et l’absence de journal. Réessayer la mise à jour (sans blocage),
puis contrôler `updated`.

Sur un autre `new seed`, appeler `py -3.11 -B $fixture external-edit $run`.
Cela change le fichier remplacé en `00` + `external-edit` + `ff`. Relancer Rust
et tenter de mettre à jour ou retirer `Primary`. Le refus doit identifier la
modification externe ; `py -3.11 -B $fixture check $run external` vérifie que les
octets externes, les autres fichiers et la sélection ont été préservés.

## 4. Exclusion mutuelle et retour vers Python

Sur un profil `new seed`, ouvrir d’abord l’exécutable Python (`launch $run
$python`). Exécuter `check-lock $run held` dans une autre console : c’est la
sonde `msvcrt.locking` utilisée par l’application Python. Tenter `launch $run
$rust` et vérifier qu’il refuse l’ouverture du profil et ne modifie ni état ni
fichiers. Fermer Python, exécuter `check-lock $run free`, puis inverser l’ordre :
ouvrir Rust, vérifier `held`, lancer Python et constater son refus. Une fois les
deux processus fermés, vérifier `free` et `seed`. Toutes les commandes du
contrôleur se lancent avec `py -3.11 -B $fixture`.

## Contrôles de préparation effectués

- Python 3.11.9, Windows et Tk 8.6 ; les cinq tests Python historiques passent.
- Les trois profils générés correspondent aux états attendus. Le moteur Python
  a servi de témoin pour reprendre les deux interruptions, mettre à jour et
  retirer le mod avec comparaison des données. Le blocage Windows provoque une
  erreur de remplacement (`WinError 5`) et le témoin Python revient à v1.
  Après une modification externe, Python refuse la mise à jour et le retrait ;
  les octets externes et l’état validé sont préservés.
- Le binaire de référence a tenu le verrou du profil isolé ; la sonde a de
  nouveau pu le prendre après fermeture du processus. Son SHA-256 est
  `e6e62392e25f0ec696eac06e4e887a49978144d29c38d78819d17c99ec080384`.
