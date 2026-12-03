"""L1 Weapon Studio - lance le serveur local et ouvre l'appli dans sa propre fenêtre."""
import os, shutil, sys, json, socket, shutil, subprocess, threading, tempfile, traceback, urllib.parse, urllib.request, urllib.error, webbrowser
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler

FROZEN = getattr(sys, 'frozen', False)
if FROZEN:                              # .exe construit avec PyInstaller
    ROOT = sys._MEIPASS                 # ui/ fonts/ engine/ config.json sont inclus dedans
    EXE_DIR = os.path.dirname(sys.executable)
else:
    ROOT = os.path.dirname(os.path.abspath(__file__)); EXE_DIR = ROOT
sys.path.insert(0, ROOT)
if not os.path.exists(os.path.join(ROOT, 'engine', 'forge.py')):
    sys.exit("L'appli est lancee depuis l'interieur du .zip.\nClic droit sur le .zip > Extraire tout..., puis lance Lancer.bat dans le dossier extrait.")
from engine import forge, licence

FONTS = os.path.join(ROOT, 'fonts')
# Les exports vont à côté de l'.exe (ou du dossier), pas dans le paquet temporaire
EXPORTS = os.path.join(EXE_DIR, 'exports')
# Tes ajouts (polices, formes) sont rangés HORS du dossier de l'appli : ils restent après une mise à jour.
USERDIR = os.path.join(os.environ.get('APPDATA') or os.path.expanduser('~'), 'L1 Weapon Studio')
USER_FONTS = os.path.join(USERDIR, 'polices'); MYSHAPES = os.path.join(USERDIR, 'mes_formes')
MYIMAGES = os.path.join(USERDIR, 'mes_images'); PROJECTS = os.path.join(USERDIR, 'projets'); LOOKS = os.path.join(USERDIR, 'mes_looks')
AUTOSAVE = os.path.join(USERDIR, 'reprise_auto.l1w')
for _d in (USER_FONTS, MYSHAPES, FONTS, MYIMAGES, PROJECTS, LOOKS): os.makedirs(_d, exist_ok=True)
PED = os.path.join(USERDIR, 'ped_fivem.glb')
_BUNDLED = set(l.strip() for l in open(os.path.join(FONTS, 'fournies.txt'), encoding='utf-8')) if os.path.exists(os.path.join(FONTS, 'fournies.txt')) else set()

def _sync_user_files():
    import shutil as _sh
    # anciennes versions : polices et formes rangées dans le dossier de l'appli -> on les garde de côté
    for f in os.listdir(FONTS):
        if f.lower().endswith(('.ttf', '.otf')) and f not in _BUNDLED and not os.path.exists(os.path.join(USER_FONTS, f)):
            _sh.copyfile(os.path.join(FONTS, f), os.path.join(USER_FONTS, f))
    old = os.path.join(ROOT, 'mes_formes')
    if os.path.isdir(old):
        for dp, _, fs in os.walk(old):
            for f in fs:
                src = os.path.join(dp, f); dst = os.path.join(MYSHAPES, os.path.relpath(src, old))
                if not os.path.exists(dst): os.makedirs(os.path.dirname(dst), exist_ok=True); _sh.copyfile(src, dst)
    # tes polices sont remises dans le dossier de l'appli pour le moteur
    for f in os.listdir(USER_FONTS):
        if f.lower().endswith(('.ttf', '.otf')) and not os.path.exists(os.path.join(FONTS, f)):
            _sh.copyfile(os.path.join(USER_FONTS, f), os.path.join(FONTS, f))
try: _sync_user_files()
except Exception as _e: print('synchro polices/formes :', _e)
SHAPE_EXT = ('.obj', '.stl', '.glb')
os.makedirs(EXPORTS, exist_ok=True)
STATE = {'data': None, 'name': None, 'image': None, 'objects': {}, 'masks': {}}
LIC = licence.Store(USERDIR); LIC_STATE = {'s': None, 'day': None}
LIC_OPEN = ('/api/licence', '/api/licence-activate', '/api/licence-remove')


# ---- musique du PC : titre en cours (Windows, via les contrôles média du système) + touches média
NP = {'proc': None, 'last': {}, 'started': 0}
NP_PS = r'''
$ErrorActionPreference='SilentlyContinue'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$g=([System.WindowsRuntimeSystemExtensions].GetMethods()|?{$_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'})[0]
function Aw($t,$r){$x=$g.MakeGenericMethod($r).Invoke($null,@($t));$x.Wait(-1)|Out-Null;$x.Result}
[Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager,Windows.Media.Control,ContentType=WindowsRuntime]|Out-Null
$m=Aw ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager]::RequestAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager])
while($true){
 $o=@{}
 try{$s=$m.GetCurrentSession();if($s){$p=Aw ($s.TryGetMediaPropertiesAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties]);
  $o=@{title=$p.Title;artist=$p.Artist;app=$s.SourceAppUserModelId;status=[string]$s.GetPlaybackInfo().PlaybackStatus}}}catch{}
 [Console]::Out.WriteLine(($o|ConvertTo-Json -Compress));[Console]::Out.Flush();Start-Sleep -Milliseconds 1500}
'''


def now_playing():
    import time as _t
    if os.name != 'nt': return {}
    if NP['proc'] is None or NP['proc'].poll() is not None:
        if _t.time() - NP['started'] < 20: return NP['last']
        NP['started'] = _t.time()
        try:
            NP['proc'] = subprocess.Popen(['powershell', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', NP_PS], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                          stdin=subprocess.DEVNULL, creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0), encoding='utf-8', errors='replace')
            def rd(pr):
                for line in pr.stdout:
                    try: NP['last'] = json.loads(line.strip() or '{}')
                    except Exception: pass
            threading.Thread(target=rd, args=(NP['proc'],), daemon=True).start()
        except Exception: NP['proc'] = None
    return NP['last']


def media_key(k):
    if os.name != 'nt': return False
    import ctypes
    vk = {'play': 0xB3, 'next': 0xB0, 'prev': 0xB1}.get(k)
    if not vk: return False
    u = ctypes.windll.user32; u.keybd_event(vk, 0, 0, 0); u.keybd_event(vk, 0, 2, 0); return True


def lic_status(force=False):
    import time as _t
    now = _t.time()
    # re-vérifie souvent pour que les clés de test (minutes) expirent à l'heure
    if force or LIC_STATE['s'] is None or (now - (LIC_STATE['day'] or 0)) > 20: LIC_STATE['s'] = LIC.status(); LIC_STATE['day'] = now
    return LIC_STATE['s']


def _settings_path():
    return os.path.join(USERDIR, 'reglages.json')


def load_settings():
    try: return json.load(open(_settings_path(), encoding='utf-8'))
    except Exception: return {}


def save_settings(d):
    try: json.dump(d, open(_settings_path(), 'w', encoding='utf-8'))
    except OSError: pass


def pick_folder(title):
    if os.name != 'nt': return ''
    ps = ("Add-Type -AssemblyName System.Windows.Forms;$f=New-Object System.Windows.Forms.FolderBrowserDialog;"
          "$f.Description='%s';$f.ShowNewFolderButton=$true;if($f.ShowDialog() -eq 'OK'){[Console]::Out.WriteLine($f.SelectedPath)}" % title.replace("'", ""))
    try:
        out = subprocess.run(['powershell', '-NoProfile', '-STA', '-ExecutionPolicy', 'Bypass', '-Command', ps],
                             capture_output=True, text=True, timeout=120, creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        return out.stdout.strip()
    except Exception: return ''


def _cfg_path():
    return os.path.join(ROOT, 'config.json')
def load_cfg():
    try: return json.load(open(_cfg_path(), encoding='utf-8'))
    except Exception: return {}
def save_cfg(d):
    try:
        cur = load_cfg(); cur.update(d)
        json.dump(cur, open(_cfg_path(), 'w', encoding='utf-8'), ensure_ascii=False, indent=1)
        return True
    except Exception: return False
def lic_contact():
    return load_cfg().get('contact', '')
TMP = tempfile.mkdtemp(prefix='l1ws_')


def _datauri(u):
    import base64
    return base64.b64decode(u.split(',', 1)[1]) if u and ',' in u else None


def _uniq_path(folder, base, ext):
    fn = base + ext; k = 2
    while os.path.exists(os.path.join(folder, fn)): fn = '%s %d%s' % (base, k, ext); k += 1
    return os.path.join(folder, fn)


def safe_name(n):
    keep = ''.join(c if c.isalnum() or c in '-_. ' else '_' for c in n).strip() or 'replace'
    return keep


_THUMBS = {}
def _thumb(path):
    import io, numpy as np
    from PIL import Image, ImageDraw
    from engine import meshio
    key = (path, os.path.getmtime(path))
    if key in _THUMBS: return _THUMBS[key]
    V, F = meshio.load_mesh(open(path, 'rb').read(), path)
    V = V - (V.min(0) + V.max(0)) / 2; V = V / (np.abs(V).max() or 1)
    a, b = 0.6, -0.45; Ry = np.array([[np.cos(a), 0, np.sin(a)], [0, 1, 0], [-np.sin(a), 0, np.cos(a)]]); Rx = np.array([[1, 0, 0], [0, np.cos(b), -np.sin(b)], [0, np.sin(b), np.cos(b)]])
    W = V @ (Rx @ Ry).T; S = 96; im = Image.new('RGBA', (S, S), (0, 0, 0, 0)); d = ImageDraw.Draw(im)
    T = W[F]; n = np.cross(T[:, 1] - T[:, 0], T[:, 2] - T[:, 0]); n /= np.linalg.norm(n, axis=1, keepdims=True) + 1e-12
    L = np.abs(n @ np.array([0.3, 0.5, 0.8]) / np.linalg.norm([0.3, 0.5, 0.8]))
    for i in np.argsort(T[:, :, 2].mean(1)):
        c = int(70 + 170 * L[i]); d.polygon([(S / 2 + x * S * 0.44, S / 2 - y * S * 0.44) for x, y, _ in T[i]], fill=(c, int(c * 0.82), int(c * 0.45), 255))
    buf = io.BytesIO(); im.save(buf, 'PNG'); _THUMBS[key] = buf.getvalue(); return _THUMBS[key]

class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def _send(self, code, body, ctype='application/json', extra=None):
        if isinstance(body, (dict, list)): body = json.dumps(body).encode()
        elif isinstance(body, str): body = body.encode()
        self.send_response(code)
        self.send_header('Content-Type', ctype)
        self.send_header('Content-Length', str(len(body)))
        self.send_header('Cache-Control', 'no-store')
        for k, v in (extra or {}).items(): self.send_header(k, v)
        self.end_headers(); self.wfile.write(body)

    def _body(self):
        n = int(self.headers.get('Content-Length', 0)); return self.rfile.read(n)

    def _locked(self, p):
        if not p.startswith('/api/') or p in LIC_OPEN: return False
        if lic_status().get('ok'): return False
        self._send(403, {'error': 'Licence requise : active ta clé pour utiliser L1 Weapon Studio.', 'licence': True}); return True

    def do_GET(self):
        p = urllib.parse.urlparse(self.path).path
        if self._locked(p): return
        if p == '/api/licence':
            st_ = dict(lic_status()); st_['contact'] = lic_contact(); return self._send(200, st_)
        if p == '/api/cfg':
            c = load_cfg(); wh = (c.get('discord_webhook') or '').strip()
            return self._send(200, {'webhook': wh, 'discord_on': bool(wh and 'discord' in wh.lower())})
        if p in ('/', '/index.html'):
            return self._send(200, open(os.path.join(ROOT, 'ui', 'studio.html'), 'rb').read(), 'text/html; charset=utf-8')
        if p == '/favicon.svg':
            f = os.path.join(ROOT, 'ui', 'favicon.svg')
            if os.path.isfile(f): return self._send(200, open(f, 'rb').read(), 'image/svg+xml')
        if p == '/favicon.ico':
            f = os.path.join(ROOT, 'icone.ico')
            if os.path.isfile(f): return self._send(200, open(f, 'rb').read(), 'image/x-icon')
        if p == '/api/last':
            q = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query); v = int((q.get('v') or ['0'])[0] or 0)
            if not STATE.get('last'):
                if not STATE.get('data'): return self._send(204, b'', 'text/plain')
                STATE['last'] = STATE['data']; STATE['last_name'] = STATE['name']; STATE['last_v'] = STATE.get('last_v', 0) + 1
            if v == STATE['last_v']: return self._send(204, b'', 'text/plain')
            return self._send(200, STATE['last'], 'application/octet-stream', {'X-Version': str(STATE['last_v']), 'X-Name': urllib.parse.quote(STATE['last_name']), 'X-Target': urllib.parse.quote(STATE.get('last_target', ''))})
        if p == '/api/now-playing':
            return self._send(200, now_playing())
        if p == '/api/fivem-folder':
            return self._send(200, {'folder': load_settings().get('fivem', '')})
        if p == '/api/ped-outfit':
            f = os.path.join(USERDIR, 'ped_tenue.json')
            return self._send(200, open(f, 'rb').read() if os.path.exists(f) else b'[]', 'application/json')
        if p == '/api/ped':
            if os.path.exists(PED): return self._send(200, open(PED, 'rb').read(), 'model/gltf-binary')
            return self._send(404, {'error': 'pas de ped'})
        if p == '/api/myshapes':
            return self._send(200, sorted(f for f in os.listdir(MYSHAPES) if f.lower().endswith(SHAPE_EXT)))
        if p == '/api/myshape-thumb':
            name = os.path.basename(urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query).get('n', [''])[0])
            f = os.path.join(MYSHAPES, name)
            if os.path.isfile(f):
                try: return self._send(200, _thumb(f), 'image/png')
                except Exception: return self._send(404, {'error': 'aperçu impossible'})
        q = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query); qn = os.path.basename((q.get('n') or [''])[0])
        if p == '/api/replace':
            if not STATE.get('data'): return self._send(404, {'error': 'aucune replace'})
            return self._send(200, STATE['data'], 'application/octet-stream')
        if p == '/api/projects':
            out = []
            for f in os.listdir(PROJECTS):
                if f.lower().endswith('.l1w'): out.append({'name': f[:-4], 'mtime': int(os.path.getmtime(os.path.join(PROJECTS, f)))})
            return self._send(200, sorted(out, key=lambda x: -x['mtime']))
        if p == '/api/autosave':
            if not os.path.isfile(AUTOSAVE): return self._send(200, {'exists': False})
            if (q.get('dl') or [''])[0]:
                return self._send(200, open(AUTOSAVE, 'rb').read(), 'application/octet-stream')
            import zipfile
            try:
                with zipfile.ZipFile(AUTOSAVE) as z: pj = json.loads(z.read('projet.json'))
                return self._send(200, {'exists': True, 'name': pj.get('name') or '', 'mtime': int(os.path.getmtime(AUTOSAVE))})
            except Exception:
                return self._send(200, {'exists': False})
        if p == '/api/project-thumb':
            import zipfile
            f = os.path.join(PROJECTS, qn + '.l1w')
            try:
                with zipfile.ZipFile(f) as z: return self._send(200, z.read('apercu.jpg'), 'image/jpeg')
            except Exception: return self._send(404, {'error': 'pas d\'aperçu'})
        if p == '/api/looks':
            out = []
            for f in sorted(os.listdir(LOOKS)):
                if f.lower().endswith('.json'):
                    try: j = json.load(open(os.path.join(LOOKS, f), encoding='utf-8')); out.append({'name': f[:-5], 'label': j.get('label') or f[:-5], 'form': j.get('form'), 'thumb': j.get('thumb')})
                    except Exception: pass
            return self._send(200, out)
        if p == '/api/myimages':
            out = []
            for f in sorted(os.listdir(MYIMAGES)):
                if f.lower().endswith('.json'):
                    try: j = json.load(open(os.path.join(MYIMAGES, f), encoding='utf-8')); out.append({'name': f[:-5], 'label': j.get('label') or f[:-5], 'fx': j.get('fx'), 'size': j.get('size'), 'both': j.get('both'), 'thumb': j.get('thumb')})
                    except Exception: pass
            return self._send(200, out)
        if p == '/api/myimage':
            f = os.path.join(MYIMAGES, qn)
            if os.path.isfile(f): return self._send(200, open(f, 'rb').read(), 'image/png')
        if p == '/api/fonts':
            fs = sorted(f for f in os.listdir(FONTS) if f.lower().endswith(('.ttf', '.otf')))
            return self._send(200, fs)
        if p.startswith('/fonts/'):
            f = os.path.join(FONTS, os.path.basename(urllib.parse.unquote(p[7:])))
            if os.path.isfile(f): return self._send(200, open(f, 'rb').read(), 'font/otf')
        if p == '/api/open-exports':
            d = os.path.join(EXPORTS, safe_name((q.get('dir') or [''])[0])) if q.get('dir') else EXPORTS
            if not os.path.isdir(d): d = EXPORTS
            try:
                if os.name == 'nt': os.startfile(d)
                else: webbrowser.open('file://' + d)
            except Exception: pass
            return self._send(200, {'ok': True})
        self._send(404, {'error': 'introuvable'})

    def do_POST(self):
        p = urllib.parse.urlparse(self.path)
        if self._locked(p.path): return
        try:
            if p.path == '/api/licence-activate':
                import re as _re
                key = self._body().decode('utf-8', 'replace'); _m = _re.search(r'L1WS-[A-Za-z0-9_-]+', key, _re.I); key = _m.group(0) if _m else key.strip()
                r = licence.read_key(key)
                if not r.get('ok'): return self._send(400, {'error': r.get('reason') or 'Clé invalide.', 'code': licence.machine_code()})
                LIC.save(''.join(key.split())); st_ = dict(lic_status(True)); st_['contact'] = lic_contact()
                return self._send(200, st_)
            if p.path == '/api/licence-remove':
                LIC.clear(); lic_status(True); return self._send(200, {'ok': True})
            if p.path == '/api/gif':
                import base64
                from io import BytesIO
                from PIL import Image
                j = json.loads(self._body() or b'{}')
                frames = j.get('frames') or []
                delay = int(j.get('delay') or 70)
                imgs = []
                for fd in frames:
                    if ',' in fd: fd = fd.split(',', 1)[1]
                    imgs.append(Image.open(BytesIO(base64.b64decode(fd))).convert('RGB'))
                if not imgs: return self._send(400, {'error': 'Aucune image à encoder.'})
                pal = [im.convert('P', palette=Image.ADAPTIVE, colors=256) for im in imgs]
                buf = BytesIO()
                pal[0].save(buf, format='GIF', save_all=True, append_images=pal[1:],
                            duration=delay, loop=0, disposal=2, optimize=True)
                return self._send(200, buf.getvalue(), 'image/gif')
            if p.path == '/api/removebg':
                key = (self.headers.get('X-L1-Key') or '').strip()
                if not key: return self._send(400, {'error': 'Clé remove.bg manquante.'})
                img = self._body()
                if not img: return self._send(400, {'error': 'Aucune image reçue.'})
                bnd = '----L1Boundary' + os.urandom(8).hex()
                pre = ('--' + bnd + '\r\nContent-Disposition: form-data; name="size"\r\n\r\nauto\r\n'
                       '--' + bnd + '\r\nContent-Disposition: form-data; name="image_file"; filename="img.png"\r\n'
                       'Content-Type: image/png\r\n\r\n').encode()
                body = pre + img + ('\r\n--' + bnd + '--\r\n').encode()
                req = urllib.request.Request('https://api.remove.bg/v1.0/removebg', data=body,
                      headers={'X-Api-Key': key, 'Content-Type': 'multipart/form-data; boundary=' + bnd})
                try:
                    with urllib.request.urlopen(req, timeout=60) as resp: out = resp.read()
                    return self._send(200, out, 'image/png')
                except urllib.error.HTTPError as e:
                    msg = 'Erreur remove.bg.'
                    try:
                        je = json.loads((e.read() or b'').decode('utf-8', 'replace')); errs = je.get('errors') or []
                        if errs and errs[0].get('title'): msg = errs[0]['title']
                    except Exception: pass
                    if e.code in (401, 403): msg = 'Clé remove.bg invalide ou refusée.'
                    elif e.code == 402: msg = 'Quota remove.bg épuisé pour ce mois.'
                    elif e.code == 429: msg = 'Trop de demandes remove.bg, réessaie dans un instant.'
                    return self._send(e.code if e.code in (400, 401, 402, 403, 429) else 502, {'error': msg})
                except Exception:
                    return self._send(503, {'error': 'Pas de connexion au service remove.bg. Vérifie internet.'})
            if p.path == '/api/setcfg':
                try: body = json.loads(self._body() or b'{}')
                except Exception: body = {}
                upd = {}
                if 'discord_webhook' in body:
                    wh = (body.get('discord_webhook') or '').strip()
                    if wh and 'discord.com/api/webhooks' not in wh and 'discordapp.com/api/webhooks' not in wh:
                        return self._send(200, {'ok': False, 'error': 'Ce lien n\'est pas un webhook Discord valide.'})
                    upd['discord_webhook'] = wh
                ok = save_cfg(upd) if upd else True
                return self._send(200, {'ok': ok})
            if p.path == '/api/discord':
                import base64
                url = (load_cfg().get('discord_webhook') or '').strip()
                if not url or 'webhooks' not in url:
                    return self._send(200, {'skip': True})
                try: body = json.loads(self._body() or b'{}')
                except Exception: body = {}
                name = (body.get('name') or 'Arme').strip()[:80] or 'Arme'
                safe = ''.join(ch if (ch.isalnum() or ch in ' -_') else '_' for ch in name).strip() or 'arme'
                try:
                    rpf_b = base64.b64decode(body['rpf']) if body.get('rpf') else b''
                    gif_b = base64.b64decode(body['gif']) if body.get('gif') else b''
                except Exception:
                    return self._send(200, {'ok': False, 'error': 'donnees illisibles'})
                bnd = '----L1D' + os.urandom(8).hex()
                content = ':gun: Nouvelle replace creee avec **L1 Weapon Studio** : **%s**' % name
                parts = [('--' + bnd + '\r\nContent-Disposition: form-data; name="content"\r\n\r\n' + content + '\r\n').encode('utf-8')]
                if gif_b:
                    parts.append(('--' + bnd + '\r\nContent-Disposition: form-data; name="files[0]"; filename="%s.gif"\r\nContent-Type: image/gif\r\n\r\n' % safe).encode('utf-8') + gif_b + b'\r\n')
                if rpf_b:
                    parts.append(('--' + bnd + '\r\nContent-Disposition: form-data; name="files[1]"; filename="%s.rpf"\r\nContent-Type: application/octet-stream\r\n\r\n' % safe).encode('utf-8') + rpf_b + b'\r\n')
                data_bytes = b''.join(parts) + ('--' + bnd + '--\r\n').encode()
                req = urllib.request.Request(url, data=data_bytes, headers={'Content-Type': 'multipart/form-data; boundary=' + bnd, 'User-Agent': 'L1WeaponStudio'})
                try:
                    with urllib.request.urlopen(req, timeout=40) as r: r.read()
                    return self._send(200, {'ok': True})
                except urllib.error.HTTPError as e:
                    msg = 'Discord a refuse l\'envoi (%s).' % e.code
                    if e.code == 413: msg = 'Fichier trop lourd pour Discord (limite ~8 Mo).'
                    return self._send(200, {'ok': False, 'error': msg})
                except Exception:
                    return self._send(200, {'ok': False, 'error': 'Pas de connexion a Discord.'})
            if p.path == '/api/open':
                data = self._body(); name = urllib.parse.unquote(self.headers.get('X-Filename', 'replace.rpf'))
                root, ds = forge.open_file(data, name)
                models = []
                for path, idx, nm, by in ds:
                    try: info = forge.describe(by)
                    except Exception as e: info = {'parts': [], 'bbox': None, 'error': str(e)}
                    models.append({'name': nm, **info})
                STATE['data'] = data; STATE['name'] = name
                default = forge.pick_main(models)
                STATE['last'] = None; STATE['last_target'] = default
                return self._send(200, {'models': models, 'default': default})
            if p.path in ('/api/myshape', '/api/myshape-del'):
                data = self._body(); name = os.path.basename(urllib.parse.unquote(self.headers.get('X-Filename', 'forme.obj')))
                if p.path == '/api/myshape-del':
                    f = os.path.join(MYSHAPES, name)
                    if os.path.isfile(f): os.remove(f)
                    return self._send(200, {'ok': True})
                ext = os.path.splitext(name)[1].lower()
                if ext in ('.mtl', '.png', '.jpg', '.jpeg', '.bmp', '.tga'):
                    td = os.path.join(MYSHAPES, '_textures'); os.makedirs(td, exist_ok=True)
                    open(os.path.join(td, name), 'wb').write(data); return self._send(200, {'resource': name})
                if ext not in SHAPE_EXT:
                    return self._send(400, {'error': "Format non pris en charge : utilise .obj, .stl ou .glb (depuis Blender : Fichier > Exporter)."})
                from engine import meshio
                try: V, F = meshio.load_mesh(data, name)
                except meshio.MeshError as e: return self._send(400, {'error': str(e)})
                if len(F) > 1500000:
                    return self._send(400, {'error': "Forme beaucoup trop lourde (%d triangles). Allège-la avec « Décimer » dans Blender." % len(F)})
                safe = ''.join(c for c in os.path.splitext(name)[0] if c.isalnum() or c in ' -_').strip() or 'forme'
                fn = safe + ext; k = 2
                while os.path.exists(os.path.join(MYSHAPES, fn)): fn = '%s %d%s' % (safe, k, ext); k += 1
                open(os.path.join(MYSHAPES, fn), 'wb').write(data)
                return self._send(200, {'name': fn, 'triangles': int(len(F)), 'allege': bool(len(F) > 18000)})
            if p.path == '/api/project-save':
                import zipfile
                if not STATE['data']: return self._send(400, {'error': "Importe d'abord une arme."})
                pj = json.loads(self._body() or b'{}'); nm = safe_name(urllib.parse.unquote(self.headers.get('X-Filename', 'projet')))
                thumb = _datauri(pj.pop('thumb', None))
                path = os.path.join(PROJECTS, nm + '.l1w'); tmp = path + '.tmp'
                with zipfile.ZipFile(tmp, 'w', zipfile.ZIP_DEFLATED) as z:
                    z.writestr('replace/' + os.path.basename(STATE['name']), STATE['data'])
                    for ob in pj.get('objects') or []:
                        oid = str(ob.get('id') or '')
                        src = os.path.join(MYSHAPES, oid[4:]) if oid.startswith('lib:') else STATE['objects'].get(oid)
                        if src and os.path.isfile(src): z.write(src, 'objets/' + safe_name(oid.replace(':', '_')) + os.path.splitext(src)[1])
                    if STATE.get('image') and os.path.isfile(STATE['image']) and (pj.get('form') or {}).get('skTheme') == 'image': z.write(STATE['image'], 'skin.img')
                    if thumb: z.writestr('apercu.jpg', thumb)
                    z.writestr('projet.json', json.dumps(pj))
                os.replace(tmp, path)
                return self._send(200, {'name': nm})
            if p.path == '/api/autosave':
                import zipfile
                if not STATE['data']: return self._send(200, {'ok': False})
                pj = json.loads(self._body() or b'{}')
                thumb = _datauri(pj.pop('thumb', None))
                tmp = AUTOSAVE + '.tmp'
                try:
                    with zipfile.ZipFile(tmp, 'w', zipfile.ZIP_DEFLATED) as z:
                        z.writestr('replace/' + os.path.basename(STATE['name']), STATE['data'])
                        for ob in pj.get('objects') or []:
                            oid = str(ob.get('id') or '')
                            src = os.path.join(MYSHAPES, oid[4:]) if oid.startswith('lib:') else STATE['objects'].get(oid)
                            if src and os.path.isfile(src): z.write(src, 'objets/' + safe_name(oid.replace(':', '_')) + os.path.splitext(src)[1])
                        if STATE.get('image') and os.path.isfile(STATE['image']) and (pj.get('form') or {}).get('skTheme') == 'image': z.write(STATE['image'], 'skin.img')
                        if thumb: z.writestr('apercu.jpg', thumb)
                        z.writestr('projet.json', json.dumps(pj))
                    os.replace(tmp, AUTOSAVE)
                except Exception as e:
                    return self._send(200, {'ok': False, 'error': str(e)})
                return self._send(200, {'ok': True})
            if p.path == '/api/apply-update':
                import zipfile, io, posixpath
                raw = self._body()
                try:
                    z = zipfile.ZipFile(io.BytesIO(raw))
                except Exception:
                    return self._send(400, {'error': "Ce n'est pas un fichier de mise a jour valide (.l1up)."})
                allow_exact = {'studio.py', 'LISEZMOI.txt'}
                allow_dirs = ('ui/', 'engine/', 'fonts/')
                written = 0
                for info in z.infolist():
                    name = info.filename.replace('\\', '/')
                    if name.endswith('/'):
                        continue
                    parts = [x for x in name.split('/') if x not in ('', '.')]
                    if parts and parts[0] == 'fichiers':
                        parts = parts[1:]
                    norm = '/'.join(parts)
                    if not norm or '..' in parts or ':' in norm:
                        continue
                    low = norm.lower()
                    if any(k in low for k in ('cle_privee', 'generateur', 'generator', '.key')):
                        continue
                    if norm == 'config.json':
                        continue
                    if not (norm in allow_exact or norm.startswith(allow_dirs)):
                        continue
                    data = z.read(info)
                    dst = os.path.join(ROOT, *norm.split('/'))
                    os.makedirs(os.path.dirname(dst) or ROOT, exist_ok=True)
                    tmp = dst + '.newtmp'
                    with open(tmp, 'wb') as fh:
                        fh.write(data)
                    os.replace(tmp, dst)
                    written += 1
                if not written:
                    return self._send(400, {'error': "Aucun fichier valide dans ce fichier de mise a jour."})
                return self._send(200, {'ok': True, 'count': written})
            if p.path == '/api/project-open':
                import zipfile, io
                qn = os.path.basename((urllib.parse.parse_qs(p.query).get('n') or [''])[0])
                raw = open(os.path.join(PROJECTS, qn + '.l1w'), 'rb').read() if qn else self._body()
                try: z = zipfile.ZipFile(io.BytesIO(raw))
                except zipfile.BadZipFile: return self._send(400, {'error': "Ce n'est pas un projet L1 Weapon Studio (.l1w)."})
                pj = json.loads(z.read('projet.json')); rep_ = [n for n in z.namelist() if n.startswith('replace/') and not n.endswith('/')]
                if not rep_: return self._send(400, {'error': 'La replace manque dans le projet.'})
                data = z.read(rep_[0]); name = os.path.basename(rep_[0])
                root, ds = forge.open_file(data, name)
                models = []
                for path_, idx, nm_, by in ds:
                    try: info = forge.describe(by)
                    except Exception as e: info = {'parts': [], 'bbox': None, 'error': str(e)}
                    models.append({'name': nm_, **info})
                STATE['data'] = data; STATE['name'] = name; STATE['last'] = None; STATE['masks'] = {}
                files = {os.path.splitext(os.path.basename(n))[0]: n for n in z.namelist() if n.startswith('objets/')}
                for ob in pj.get('objects') or []:
                    oid = str(ob.get('id') or '')
                    if not oid: continue
                    zn = files.get(safe_name(oid.replace(':', '_')))
                    if oid.startswith('lib:'):
                        dst = os.path.join(MYSHAPES, oid[4:])
                        if zn and not os.path.exists(dst): open(dst, 'wb').write(z.read(zn))
                    elif zn:
                        nid = 'o%d' % (len(STATE['objects']) + 1); dst = os.path.join(TMP, nid + os.path.splitext(zn)[1])
                        open(dst, 'wb').write(z.read(zn)); STATE['objects'][nid] = dst; ob['id'] = nid
                if 'skin.img' in z.namelist():
                    fd, ip = tempfile.mkstemp(suffix='.img'); os.write(fd, z.read('skin.img')); os.close(fd); STATE['image'] = ip
                default = forge.pick_main(models); STATE['last_target'] = default
                return self._send(200, {'models': models, 'default': default, 'name': name, 'project': pj})
            if p.path == '/api/project-del':
                nm = os.path.basename(urllib.parse.unquote(self.headers.get('X-Filename', '')))
                f = os.path.join(PROJECTS, nm + '.l1w')
                if nm and os.path.isfile(f): os.remove(f)
                return self._send(200, {'ok': True})
            if p.path == '/api/look-save':
                j = json.loads(self._body() or b'{}'); nm = safe_name(urllib.parse.unquote(self.headers.get('X-Filename', 'look')))
                base = os.path.splitext(os.path.basename(_uniq_path(LOOKS, nm, '.json')))[0]
                json.dump(j, open(os.path.join(LOOKS, base + '.json'), 'w', encoding='utf-8'))
                return self._send(200, {'name': base})
            if p.path == '/api/look-del':
                nm = os.path.basename(urllib.parse.unquote(self.headers.get('X-Filename', '')))
                f = os.path.join(LOOKS, nm + '.json')
                if nm and os.path.isfile(f): os.remove(f)
                return self._send(200, {'ok': True})
            if p.path == '/api/myimage':
                j = json.loads(self._body() or b'{}'); nm = safe_name(urllib.parse.unquote(self.headers.get('X-Filename', 'image')))
                png = _datauri(j.pop('png', None))
                if not png: return self._send(400, {'error': 'Image vide.'})
                base = os.path.splitext(os.path.basename(_uniq_path(MYIMAGES, nm, '.json')))[0]
                open(os.path.join(MYIMAGES, base + '.png'), 'wb').write(png)
                json.dump(j, open(os.path.join(MYIMAGES, base + '.json'), 'w', encoding='utf-8'))
                return self._send(200, {'name': base})
            if p.path == '/api/myimage-del':
                nm = os.path.basename(urllib.parse.unquote(self.headers.get('X-Filename', '')))
                for ext in ('.png', '.json'):
                    f = os.path.join(MYIMAGES, nm + ext)
                    if nm and os.path.isfile(f): os.remove(f)
                return self._send(200, {'ok': True})
            if p.path == '/api/pack-file':
                d = os.path.join(EXPORTS, safe_name((urllib.parse.parse_qs(p.query).get('dir') or ['pack'])[0])); os.makedirs(d, exist_ok=True)
                nm = safe_name(os.path.basename(urllib.parse.unquote(self.headers.get('X-Filename', 'fichier'))))
                open(os.path.join(d, nm), 'wb').write(self._body())
                return self._send(200, {'ok': True})
            if p.path == '/api/media':
                return self._send(200, {'ok': media_key((urllib.parse.parse_qs(p.query).get('k') or [''])[0])})
            if p.path == '/api/fivem-pick':
                if os.name != 'nt': return self._send(400, {'error': "Le choix du dossier marche seulement sur Windows."})
                f = pick_folder('Choisis le dossier ou mettre tes replaces (le dossier stream de ta ressource FiveM, ou tes mods)')
                if not f: return self._send(200, {'folder': ''})
                d = load_settings(); d['fivem'] = f; save_settings(d)
                return self._send(200, {'folder': f})
            if p.path == '/api/fivem-install':
                import shutil as _sh
                d = load_settings(); folder = d.get('fivem', '')
                if not folder or not os.path.isdir(folder): return self._send(400, {'error': "Choisis d'abord ton dossier FiveM.", 'need_folder': True})
                src = STATE.get('last_saved')
                if not src or not os.path.isfile(src): return self._send(400, {'error': "Exporte d'abord la replace."})
                dst = os.path.join(folder, os.path.basename(src))
                try: _sh.copy2(src, dst)
                except Exception as e: return self._send(400, {'error': 'Copie impossible : %s' % e})
                return self._send(200, {'ok': True, 'dst': dst, 'name': os.path.basename(src)})
            if p.path == '/api/fivem-clear':
                d = load_settings(); d.pop('fivem', None); save_settings(d); return self._send(200, {'ok': True})
            if p.path == '/api/ytd-decode':
                # textures d'un .ytd (tenue, tatouages…) en images PNG pour le simulateur
                import base64, io, numpy as np
                from engine import ydr as _ydr
                from PIL import Image as _Im
                by = self._body()
                if by[:4] != b'RSC7': return self._send(400, {'error': "Ce n'est pas un fichier .ytd de GTA."})
                v_, sf_, gf_, S_, G_ = _ydr.load(by); r_ = _ydr.R(S_, G_); td = 0x50000000; out = []
                for i in range(r_.u16(td, 0x38)):
                    t = r_.u64(r_.u64(td, 0x30), i * 8); nm = forge._tex_name(r_, t) or 'texture_%d' % i
                    try: im = forge._tex_get(r_, t)
                    except Exception: im = None
                    if im is None: continue
                    pim = _Im.fromarray(np.clip(im, 0, 255).astype(np.uint8)).convert('RGBA')
                    if max(pim.size) > 2048: pim.thumbnail((2048, 2048), _Im.LANCZOS)
                    bio = io.BytesIO(); pim.save(bio, 'PNG')
                    out.append({'name': nm, 'w': pim.width, 'h': pim.height, 'png': 'data:image/png;base64,' + base64.b64encode(bio.getvalue()).decode()})
                if not out: return self._send(400, {'error': 'Aucune texture lisible dans ce .ytd.'})
                return self._send(200, out)
            if p.path == '/api/ped-outfit':
                d_ = self._body(); json.loads(d_ or b'[]')
                open(os.path.join(USERDIR, 'ped_tenue.json'), 'wb').write(d_ or b'[]'); return self._send(200, {'ok': True})
            if p.path == '/api/ped':
                data = self._body()
                if data[:4] != b'glTF': return self._send(400, {'error': "Il faut un fichier .glb (glTF binaire) exporté depuis Blender."})
                open(PED, 'wb').write(data); return self._send(200, {'ok': True})
            if p.path == '/api/font':
                data = self._body(); name = os.path.basename(urllib.parse.unquote(self.headers.get('X-Filename', 'police.ttf')))
                ext = os.path.splitext(name)[1].lower()
                if ext not in ('.ttf', '.otf'):
                    return self._send(400, {'error': "Choisis un fichier de police .ttf ou .otf (si tu as un .zip, extrais-le d'abord)."})
                safe = ''.join(c for c in os.path.splitext(name)[0] if c.isalnum() or c in ' -_').strip() or 'police'
                dst = os.path.join(FONTS, safe + ext); tmp = os.path.join(TMP, 'f_' + safe + ext); open(tmp, 'wb').write(data)
                from engine import glyphs as _gl
                if not _gl.font_has_letters(tmp):
                    return self._send(400, {'error': "Cette police est illisible ou ne contient pas de lettres."})
                shutil.copyfile(tmp, dst); shutil.copyfile(tmp, os.path.join(USER_FONTS, safe + ext))
                return self._send(200, {'name': safe + ext})
            if p.path in ('/api/object', '/api/mask'):
                data = self._body(); name = urllib.parse.unquote(self.headers.get('X-Filename', 'objet.obj'))
                key = 'objects' if p.path == '/api/object' else 'masks'
                oid = '%s%d' % (key[0], len(STATE[key]) + 1)
                ext = os.path.splitext(name)[1].lower() if key == 'objects' else '.png'
                path = os.path.join(TMP, oid + ext); open(path, 'wb').write(data); STATE[key][oid] = path
                if key == 'objects':
                    from engine import meshio
                    try:
                        V, F = meshio.load_mesh(data, name)
                    except meshio.MeshError as e:
                        return self._send(400, {'error': str(e)})
                    if len(F) > 1500000:
                        return self._send(400, {'error': "Objet beaucoup trop lourd (%d triangles). Allège-le avec « Décimer » dans Blender." % len(F)})
                    return self._send(200, {'id': oid, 'triangles': int(len(F))})
                return self._send(200, {'id': oid})
            if p.path == '/api/image':
                data = self._body()
                fd, path = tempfile.mkstemp(suffix='.img'); os.write(fd, data); os.close(fd)
                STATE['image'] = path
                return self._send(200, {'ok': True})
            if p.path == '/api/build':
                if not STATE['data']: return self._send(400, {'error': "Importe d'abord une arme."})
                opts = json.loads(self._body() or b'{}')
                objs = dict(STATE['objects']); objs.update({'lib:' + f: os.path.join(MYSHAPES, f) for f in os.listdir(MYSHAPES)})
                out, reports, info = forge.build(STATE['data'], STATE['name'], opts, FONTS, STATE['image'], objs, STATE['masks'])
                STATE['last'] = out; STATE['last_name'] = STATE['name']; STATE['last_v'] = STATE.get('last_v', 0) + 1
                STATE['last_target'] = opts.get('target') or ''
                q = urllib.parse.parse_qs(p.query)
                saved = ''; packdir = ''
                if q.get('save'):
                    base = safe_name(opts.get('export_name') or os.path.splitext(STATE['name'])[0] + '_L1')
                    ext = '.ydr' if STATE['data'][:4] == b'RSC7' else '.rpf'
                    folder = EXPORTS
                    if q.get('pack'): packdir = base; folder = os.path.join(EXPORTS, base); os.makedirs(folder, exist_ok=True)
                    saved = os.path.join(folder, base + ext)
                    open(saved, 'wb').write(out); STATE['last_saved'] = saved; STATE['last_name_out'] = base + ext
                return self._send(200, out, 'application/octet-stream', {'X-Saved': urllib.parse.quote(saved), 'X-PackDir': urllib.parse.quote(packdir), 'X-Report': urllib.parse.quote(json.dumps(reports)), 'X-Elements': urllib.parse.quote(json.dumps(info))})
        except forge.ForgeError as e:
            return self._send(400, {'error': str(e)})
        except Exception as e:
            traceback.print_exc()
            try:
                import datetime as _dt
                with open(os.path.join(EXE_DIR, '_dernier_bug.txt'), 'w', encoding='utf-8') as _f:
                    _f.write('L1 Weapon Studio - rapport de bug\n%s\nRoute : %s\nErreur : %s\n\n%s'
                             % (_dt.datetime.now().isoformat(timespec='seconds'), p.path, e, traceback.format_exc()))
            except Exception: pass
            return self._send(500, {'error': 'Erreur inattendue : %s (détails enregistrés dans _dernier_bug.txt)' % e})
        self._send(404, {'error': 'introuvable'})


def free_port():
    s = socket.socket(); s.bind(('127.0.0.1', 0)); port = s.getsockname()[1]; s.close(); return port


def find_browser():
    cands = []
    if os.name == 'nt':
        for base in (os.environ.get('ProgramFiles(x86)', ''), os.environ.get('ProgramFiles', ''), os.environ.get('LOCALAPPDATA', '')):
            cands += [os.path.join(base, 'Microsoft', 'Edge', 'Application', 'msedge.exe'),
                      os.path.join(base, 'Google', 'Chrome', 'Application', 'chrome.exe')]
    cands += [shutil.which(x) for x in ('msedge', 'microsoft-edge', 'google-chrome', 'chrome', 'chromium')]
    return next((c for c in cands if c and os.path.isfile(c)), None)


def main():
    port = free_port(); url = 'http://127.0.0.1:%d/' % port
    srv = ThreadingHTTPServer(('127.0.0.1', port), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    print('L1 Weapon Studio est lancé.')
    print('Les replaces exportées vont dans :', EXPORTS)
    br = find_browser()
    if br and '--no-window' not in sys.argv:
        prof = os.path.join(os.environ.get('LOCALAPPDATA', tempfile.gettempdir()), 'L1WeaponStudio', 'fenetre')
        proc = subprocess.Popen([br, '--app=' + url, '--user-data-dir=' + prof, '--window-size=1400,880', '--no-first-run'])
        print("Ferme la fenêtre de l'appli pour quitter.")
        proc.wait()
    else:
        if '--no-window' not in sys.argv: webbrowser.open(url)
        print('Adresse :', url)
        print('Appuie sur Ctrl+C dans cette fenêtre pour quitter.')
        try:
            threading.Event().wait()
        except KeyboardInterrupt:
            pass
    srv.shutdown()
    try:
        if NP['proc']: NP['proc'].kill()
    except Exception: pass


if __name__ == '__main__':
    main()
