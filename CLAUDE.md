# L1 Weapon Studio — Guide complet pour Claude Code

> Ce document donne à Claude Code tout le contexte pour reprendre, maintenir et
> améliorer l'application. Lis-le en entier avant de modifier quoi que ce soit.

---

## 1. C'est quoi

Application de bureau **locale** qui permet de créer des *replaces* d'armes FiveM /
GTA V (des skins `.rpf`) personnalisées avec la marque **L1** (auteur : **Fresh**,
Discord `.gg/l1market`).

- Backend **Python** (`studio.py`) = petit serveur HTTP local.
- Frontend = **un seul fichier** `ui/studio.html` (CSS + HTML + un gros `<script>`),
  avec un aperçu **3D WebGL** en temps réel.
- Moteur de génération des fichiers de jeu dans `engine/` (surtout `forge.py`).
- Tourne **100 % en local** sur le PC Windows du client. Aucun cloud.
- L'app est **vendue** à des clients et protégée par une **licence**.

Règle d'or du produit : **l'aperçu (frontend JS) et le rendu final (export Python)
doivent être visuellement identiques.** Toute fonctionnalité de rendu se code donc
**des deux côtés** (JS pour l'aperçu, Python pour l'export).

---

## 2. Lancer l'app

- `Installer.bat` → installe les dépendances Python (`requirements.txt`).
- `Lancer.bat` → démarre `studio.py`, qui choisit un port libre, sert
  `ui/studio.html` et ouvre une fenêtre/navigateur sur `http://127.0.0.1:<port>`.
- Dépendances principales : `numpy`, `Pillow` (voir `requirements.txt`).

### Serveur de test (dev)
Pour tester sans écran de licence :
1. Copier le dossier dans un dossier temporaire.
2. Dans la copie, patcher `_locked` pour renvoyer `False` (bypass licence).
3. Fixer un port (`port = 8799`) au lieu de `free_port()`.
4. Lancer `python3 studio.py --no-window`.
5. `curl http://127.0.0.1:8799/...`
L'écran d'accueil (home) et le tuto bloquent les captures headless :
mettre `localStorage l1tuto_done=1` et fermer le home avant de screenshot.
Depuis la v117, l'écran de démarrage galaxie (`#l1splash`) attend un clic : appeler `$('l1spGo').click()` (une fois la barre pleine) ou supprimer `#l1splash`.

---

## 3. Arborescence (rôle de chaque fichier)

```
studio.py                 Serveur HTTP + API /api/* + licence + config + proxy Discord
                          + autosave + mise à jour en 1 clic. ROOT = dossier de l'app.
ui/studio.html            TOUT le frontend (un seul fichier) :
                            - viewer 3D WebGL
                            - toute l'UI (onglets Skin / Déco / Pièces / Export…)
                            - moteur d'aperçu des styles : themeCol()
                            - peinture / pièces / décals / usure / stickers
                            - orchestration de l'export (build/opts)
                            - GIF / vidéo / pack / catalogue / variantes
                            - envoi Discord, autosave, bouton MAJ, thèmes d'interface
engine/forge.py           CŒUR : lit/écrit .rpf et .ydr, "cuit" les skins
                            (theme_map / theme_map2), décals, usure, finition par
                            pièce, peintures, textures (DXT), compression zlib.
                            == le miroir Python de l'aperçu JS.
engine/rpf.py             Lecture/écriture de l'archive RPF (format GTA V).
engine/ydr.py             Lecture/écriture des modèles YDR (drawable).
engine/dxt.py             Compression/décompression des textures DXT (DDS).
engine/meshio.py          Import de modèles perso (.obj/.stl/.glb) → géométrie.
engine/glyphs.py          Rendu de texte/glyphes pour les décals.
engine/shapes.py          Formes vectorielles pour les décals/logos.
engine/toy_shapes.py      Petites formes de test/démo.
engine/hashes.py          Hash "jenkins" GTA (noms de fichiers/ressources).
engine/licence.py         Vérification de la licence CÔTÉ CLIENT (clé PUBLIQUE).
engine/*.json             Données : emissive.json, texdict_tpl.json.
config.json               { contact, discord_webhook }. Voyage avec l'app vendue.
                          (Le vrai webhook est retiré de ce pack : placeholder.)
fonts/                    Polices utilisées pour les textes/décals cuits.
_build/                   Spec PyInstaller (build .exe optionnel) + icône.
LISEZMOI.txt              Changelog + notice affichée aux utilisateurs.
Lancer.bat / Installer.bat  Scripts de lancement / installation (Windows).
```

### ⚠️ NON inclus, et ça doit le rester
Le **générateur de clés** (clé **privée**, `cle_privee.key`, dossier
`L1_Generateur_de_cles`) est un projet **séparé** qui **ne doit JAMAIS** être
livré à un client ni inclus dans un pack. Voir §6.

---

## 4. Déroulé de l'app (data flow)

1. **Démarrage** : `Lancer.bat` → `studio.py` → port libre → sert `studio.html`
   → écran licence (si pas activée) → écran d'accueil → on charge une arme.
2. **Charger une arme** : glisser-déposer un `.rpf`/`.ydr` → `POST /api/replace`
   (ou `/api/open`) → `forge` parse → renvoie la géométrie (pos/nor/uv/idx) +
   les textures de base → rendu WebGL dans le navigateur.
3. **Personnaliser** : tout se fait **côté client** en aperçu (style via
   `themeCol`, couleurs, finition, pièces, décals, usure, stickers…). L'état
   global vit dans l'objet **`st`**.
4. **Exporter** : le front rassemble les options (`opts()`) → `POST /api/build`
   → `forge.process()` **cuit** tout dans le `.rpf` à l'identique de l'aperçu →
   renvoie le `.rpf` → téléchargé + éventuellement **envoyé sur Discord**.

L'état serveur de l'arme chargée vit dans le dict **`STATE`** (données binaires,
objets, image de skin…).

---

## 5. Les systèmes clés (et où ils vivent)

### Styles de skin
- **Aperçu (JS)** : fonction `themeCol(theme, Wg, Hg, c1, c2, c3, scale, imgData)`
  dans `studio.html`. Chaque style = un bloc `if(theme==='x'){ … return out; }`
  (helpers : `_fbmJS`, `_hsv2rgb` [0..1], `hexRgb` [0..255], `set(i,[r,g,b])`).
- **Export (Py)** : `theme_map(theme, w, h, c1, c2, c3, image, scale)` dans
  `forge.py` (helpers : `_fbm`, `_hsv2rgb`, `_hex`). Grilles `u`, `v` = coords 0..1.
- **Enregistrer un nouveau style** → l'ajouter à :
  1. un bloc dans `themeCol` (JS)  2. un `if theme==` dans `theme_map` (Py)
  3. le `<select id="skTheme">`  4. le tableau `SKIN_GALLERY`  5. `RAND_THEMES`.

### Mélangeur de 2 styles (v95)
- `theme2` + `mix` dans le payload skin. JS : mélange deux sorties `themeCol`.
  Py : `theme_map2(theme, theme2, mix, …)` qui enveloppe `theme_map`
  (mix=0 ou pas de theme2 ⇒ identique à `theme_map`, donc rétrocompatible).

### Peinture / pièces
- Peintures = entrées `st.paints` (masque UV + couleur/détail/glow). `applyPaints`
  (JS) et les boucles de peinture de `forge.py`. Couleur/finition/néon **par
  pièce** via l'index de géométrie (`part_finish`, `computeParts`, `partMaskArr`).

### Décals / texte / usure
- Décals : `drawStyle` (JS) + polices `fonts/` + `glyphs.py`/`shapes.py` (Py).
- Usure : `agePass` (JS) + `_age_tex` (Py).

### Export & promo
- `build()`/`opts()` (JS) → `/api/build` → `forge.process()` (Py).
  `st.exporting` conditionne l'inclusion du skin/usure dans la cuisson.
- Promo : `captureGif`, `recordTurn` (vidéo), `exportPack`, catalogue, kit,
  variantes de couleurs (`window.__batch=true` pendant les boucles multi-fichiers
  — ces boucles **n'envoient pas** sur Discord pour éviter le spam).

### Envoi Discord auto (v88–v89)
- `config.json` → `discord_webhook`. Le serveur fait proxy : `POST /api/discord`
  (multipart : contenu + GIF + .rpf) vers l'URL du webhook. `GET /api/cfg`
  renvoie `{ webhook, discord_on }` ; `POST /api/setcfg` enregistre.
- Le front envoie à l'export si `st.discordOn` (sur « Exporter la replace » **et**
  « Exporter le pack »). **Le réglage est caché** (`#dcGrp` en `display:none`) :
  le client ne peut ni le voir ni le couper.

### Autosave (v94)
- `POST /api/autosave` (sauve), `GET /api/autosave` (meta) / `?dl=1` (télécharge).
  Fichier `reprise_auto.l1w` dans le dossier utilisateur (hors `projets/`, donc
  invisible dans « Mes projets » / le catalogue). Bannière « Reprendre » au
  démarrage. Déclenché ~30 s après une modif (flag `l1dirty`).

### Mise à jour en 1 clic (v96)  ← format de MAJ préféré
- Bouton **« 🔄 MAJ »** → le client choisit un fichier **`.l1up`** →
  `POST /api/apply-update`. Le serveur ouvre le zip, **n'écrit QUE** les chemins
  autorisés (`studio.py`, `ui/`, `engine/`, `fonts/`, `LISEZMOI.txt`) et **rejette**
  tout le reste : `..` (traversal), chemins absolus, `cle_privee`/`generateur`/
  `.key`, et **`config.json`** (pour ne jamais écraser le webhook local).
- Un `.l1up` = un simple zip **à plat** (`studio.py`, `ui/studio.html`,
  `engine/forge.py`, `LISEZMOI.txt`).

### Thèmes d'interface (v92)
- `L1_THEMES` = jeux de variables CSS, appliqués via
  `document.documentElement.style.setProperty`, choix gardé en `localStorage`.

### Générateur de nom + description (v93)
- `GN_ADJ` / `GN_NOUN` → un nom commercial + une description de vente à copier.
  **Ne touche pas** au « Nom du fichier » (qui doit garder le nom d'origine
  pour que le replace fonctionne en jeu).

---

## 6. Licence & SÉCURITÉ (critique — à respecter absolument)

- `engine/licence.py` vérifie les clés client avec une clé **publique** intégrée.
- Le **générateur** de clés (clé **privée** + `cle_privee.key`, dossier
  `L1_Generateur_de_cles`) est un **projet séparé**. Il ne doit **JAMAIS** être
  inclus dans l'app vendue ni dans un pack/.l1up.
- **Avant chaque livraison**, vérifier que le paquet contient **0** fichier dont
  le nom contient : `cle_privee`, `generateur`, `generator`, `.key`.
  (Le point d'API `/api/apply-update` applique déjà ce filtre côté runtime.)
- `config.json` → `discord_webhook` est un secret de Fresh : ne pas le committer
  dans un dépôt partagé (ici il est remplacé par un placeholder).

---

## 7. Workflow de dev & déploiement

### Versionner
- Incrémenter `<div class="bv">Version N · Édition Pro</div>` dans `studio.html`.
- Préfixer un bloc de changelog en haut de `LISEZMOI.txt`.

### Valider avant de livrer
- JS : extraire le plus gros `<script>` de `studio.html` et `node --check`.
- Python : `python3 -c "import ast; ast.parse(open('studio.py').read())"`
  (idem `engine/forge.py`).
- Nouveaux styles : rendre un échantillon (`theme_map`) à petite taille et
  vérifier shape `(h, w, 3)` + pas d'exception.
- Idéal : tester un **vrai export** sur une arme `.rpf` (voir serveur de test §2).

### Deux formats de distribution
1. **Bootstrap** `L1_Maj_vN.zip` : dossier `fichiers/` (studio.py, ui/, engine/,
   LISEZMOI.txt, **config.json** avec le webhook) + `Mettre_a_jour.bat` robuste
   (trouve le dossier de l'app tout seul ; prévient si lancé depuis le zip).
   Sert à amener un client sur une version qui possède le bouton MAJ.
2. **1 clic** `L1_Maj_vN.l1up` : zip **à plat** appliqué via le bouton « MAJ ».
   **Format préféré depuis la v96.** Ne JAMAIS y mettre `config.json`
   (sinon on écraserait le webhook local du client).

---

## 8. Conventions & pièges connus

- `studio.html` est **un seul fichier**. Repères : commentaires de section
  `/* ===== … ===== */`. `$()` = `getElementById`. `st` = état global.
  `stMsg(txt, 'ok'|'err')` et `l1Modal(titre, html, boutons)` = retours UI.
- **Parité aperçu ↔ export** : sacro-sainte. Toute logique de rendu se double.
- Pièges :
  - `urllib` doit être importé **au niveau module** dans `studio.py` (un import
    local a déjà cassé **tous** les POST → `UnboundLocalError`).
  - Pas de raccourci clavier à touche unique qui déclenche une action destructive
    (un export part sur Discord !).
  - L'overlay d'accueil/tuto bloque les captures headless.
  - Écrire un fichier via un outil peut être tronqué : toujours réécrire depuis
    la source, jamais depuis une sortie d'outil tronquée.

---

## 9. Idées / backlog (améliorations futures)

Effet de tir (muzzle flash) sur les visuels promo • comparer 2 armes côte à côte •
pack de couleurs en 1 clic • bibliothèque de stickers • QR code boutique •
édition limitée numérotée • aperçu « en main » • sauvegarde de presets de look.

---

## 10. Prompt de démarrage (à coller dans Claude Code)

> Voir le fichier `PROMPT_DEMARRAGE.txt` fourni à côté de ce guide.

## graphify

This project has a knowledge graph at graphify-out/ with god nodes, community structure, and cross-file relationships.

Rules:
- When graphify-out/graph.json exists, run `graphify query "<question>"` before your first grep, search or source-file read for a codebase question, and put this rule in every subagent prompt that explores code. Read raw files only for lines the graph or an earlier read already located. Use `graphify path "<A>" "<B>"` for relationships and `graphify explain "<concept>"` for focused concepts. When the answer is under a Markdown heading, `graphify section "<heading>"` prints that section's text, so the .md need not be opened. These return a scoped subgraph, usually much smaller than GRAPH_REPORT.md or raw grep output.
- If graphify-out/wiki/index.md exists, use it for broad navigation instead of raw source browsing.
- Read graphify-out/GRAPH_REPORT.md only for broad architecture review or when query/path/explain do not surface enough context.
- After modifying code, run `graphify update .` to keep the graph current (AST-only, no API cost).
- A committed graphify-out/graph.json is rewritten whole on every build, so a large diff to it in a pull request is expected. Do not flag it as churn or suggest skipping the graph rebuild or its hooks.

---

## 11. Version Rust (v97+) et mises à jour automatiques (v98+)

- **L'app livrée = `src-tauri/`** (Rust + Tauri v2). `studio.py` et `engine/*.py`
  ne servent plus que de référence. Toute nouvelle logique se code en **Rust**
  (`src-tauri/src/engine/`, routes dans `src-tauri/src/server.rs`) ; l'interface
  reste `ui/studio.html`, embarquée dans l'exe à la compilation.
- **Parité** : le Rust suit l'aperçu JS (`theme.rs` = port de `themeCol`). Tout
  nouveau style/effet = bloc JS **et** port Rust, vérifié contre l'aperçu.
- **Version** : uniquement `version` dans `src-tauri/Cargo.toml` (ex. `99.0.0`) ;
  le libellé « Version N » de l'UI est injecté automatiquement.
- **Publier une MAJ** : bloc « NOUVEAU EN VERSION N » en haut de `LISEZMOI.txt`,
  commit + push, puis `.\release.ps1` (ou `-Draft` pour un brouillon invisible).
  Le script vérifie les fichiers interdits, compile, publie l'exe + son
  `.sha256` sur GitHub Releases.
- **Côté client** : au lancement, `/api/update-check` interroge la dernière
  release **publiée** (brouillons et pré-versions ignorés → on peut travailler
  sur une MAJ sans rien casser chez les clients). Pop-up → `/api/update-install`
  (téléchargement, contrôle taille + SHA-256, échange de l'exe, l'ancien devient
  `.exe.old` supprimé au lancement suivant) → autosave → `/api/restart`.
- **Dev** : `cargo build` (debug) n'a jamais de MAJ auto. Variables de test (debug
  uniquement) : `L1_DEV_NOLIC=1` (sans licence), `L1_FAKE_VERSION=90.0.0`
  (simuler une vieille version), lancer avec `--no-window` (port 47815).

Depuis la v126 : /api/build?save=1&dc=1 garde la replace côté serveur (dc_pend, en-tête X-Dc) ; la page envoie le GIF avec pid, sinon le serveur envoie seul après 45 s. La fermeture de la fenêtre attend la fin des envois (discord_pending).

## 12. Licences : suivi et blocage à distance (v108+)

- Chaque message Discord (export + « Licence activée ») contient le nom du client,
  le n° de clé (6 hexa) et le code PC → repérer une clé utilisée sur plusieurs PC.
- Bloquer une clé : `.\bloquer_cle.ps1 <n°>` (`-Debloquer` pour annuler) → modifie
  `revoked.txt` à la racine, commit + push. L'appli le relit au lancement puis toutes
  les 2 h (copie locale `cles_bloquees.txt` : hors ligne, la clé reste bloquée).
- Lier une clé à un PC : remplir « Code PC » dans le générateur (le client le copie
  depuis l'écran de licence).
- Webhook : embarqué brouillé à la compilation depuis `config.json` local (gitignoré).
  Grosses replaces : .zip, puis découpe en parties si > limite Discord.
- Alléger : option `max_tex` (0/2048/1024/512) → `shrink_file` dans forge.rs saute les
  plus grands niveaux de mipmap (pointeur avancé, octets libérés mis à zéro).
- Erreurs clients → Discord : `/api/report-error` (JS) + panic hook `install_crash_report`.
  1 fois par erreur, 8 max par lancement ; jamais en debug sauf `L1_REPORT_TEST=1`.
