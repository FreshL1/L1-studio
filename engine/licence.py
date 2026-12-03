"""Licences L1 Weapon Studio.

Une clé = quelques infos (client, date de fin, PC autorisé) + une signature Ed25519.
L'appli ne contient que la clé PUBLIQUE : elle peut vérifier une clé mais pas en fabriquer.
Seul le générateur de clés (gardé par le vendeur) a la clé privée.
"""
import base64, datetime, hashlib, json, os, struct

# ---------------------------------------------------------------- Ed25519 (RFC 8032), Python pur
_p = 2 ** 255 - 19
_q = 2 ** 252 + 27742317777372353535851937790883648493
_d = -121665 * pow(121666, _p - 2, _p) % _p
_I = pow(2, (_p - 1) // 4, _p)


def _inv(x): return pow(x, _p - 2, _p)


def _xrecover(y):
    xx = (y * y - 1) * _inv(_d * y * y + 1)
    x = pow(xx, (_p + 3) // 8, _p)
    if (x * x - xx) % _p != 0: x = (x * _I) % _p
    if (x * x - xx) % _p != 0: return None
    if x % 2 != 0: x = _p - x
    return x


_By = 4 * _inv(5) % _p
_B = (_xrecover(_By), _By, 1, _xrecover(_By) * _By % _p)


def _add(P, Q):
    x1, y1, z1, t1 = P; x2, y2, z2, t2 = Q
    a = (y1 - x1) * (y2 - x2) % _p; b = (y1 + x1) * (y2 + x2) % _p
    c = t1 * 2 * _d * t2 % _p; dd = z1 * 2 * z2 % _p
    e, f, g, h = b - a, dd - c, dd + c, b + a
    return (e * f % _p, g * h % _p, f * g % _p, e * h % _p)


def _mul(s, P):
    Q = (0, 1, 1, 0)
    while s > 0:
        if s & 1: Q = _add(Q, P)
        P = _add(P, P); s >>= 1
    return Q


def _enc(P):
    x, y, z, _ = P; zi = _inv(z); x = x * zi % _p; y = y * zi % _p
    return int.to_bytes(y | ((x & 1) << 255), 32, 'little')


def _dec(s):
    if len(s) != 32: return None
    y = int.from_bytes(s, 'little'); sign = y >> 255; y &= (1 << 255) - 1
    if y >= _p: return None
    x = _xrecover(y)
    if x is None: return None
    if (x & 1) != sign: x = _p - x
    return (x, y, 1, x * y % _p)


def _eq(P, Q):
    return (P[0] * Q[2] - Q[0] * P[2]) % _p == 0 and (P[1] * Q[2] - Q[1] * P[2]) % _p == 0


def _h(m): return int.from_bytes(hashlib.sha512(m).digest(), 'little')


def _expand(sk):
    h = hashlib.sha512(sk).digest(); a = int.from_bytes(h[:32], 'little')
    a &= (1 << 254) - 8; a |= 1 << 254
    return a, h[32:]


def public_key(sk): return _enc(_mul(_expand(sk)[0], _B))


def sign(sk, msg):
    a, pre = _expand(sk); A = _enc(_mul(a, _B))
    r = _h(pre + msg) % _q; R = _enc(_mul(r, _B))
    s = (r + _h(R + A + msg) * a) % _q
    return R + int.to_bytes(s, 32, 'little')


def verify(pk, msg, sig):
    if len(sig) != 64: return False
    A = _dec(pk); R = _dec(sig[:32])
    if A is None or R is None: return False
    s = int.from_bytes(sig[32:], 'little')
    if s >= _q: return False
    return _eq(_mul(s, _B), _add(R, _mul(_h(sig[:32] + pk + msg) % _q, A)))


# ---------------------------------------------------------------- clés
PREFIX = 'L1WS-'
EPOCH = datetime.date(2024, 1, 1)
EPOCH_DT = datetime.datetime(2024, 1, 1, tzinfo=datetime.timezone.utc)


def _now_min():
    return int((datetime.datetime.now(datetime.timezone.utc) - EPOCH_DT).total_seconds() // 60)
PUBLIC_KEY = bytes.fromhex('04a073add10a50f147ae8eb813e509c7ebd6a2dc929b1b7c513e2fdb02e0453c')


def machine_code():
    """Code PC lisible (10 caractères) : le client te l'envoie pour une clé liée à son PC."""
    raw = ''
    try:
        import winreg
        k = winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r'SOFTWARE\Microsoft\Cryptography', 0, winreg.KEY_READ | getattr(winreg, 'KEY_WOW64_64KEY', 0))
        raw = winreg.QueryValueEx(k, 'MachineGuid')[0]
    except Exception:
        try: raw = open('/etc/machine-id').read().strip()
        except Exception:
            import uuid; raw = '%012x' % uuid.getnode()
    c = base64.b32encode(hashlib.sha256(('L1WS|' + raw).encode()).digest()).decode()[:10]
    return c[:5] + '-' + c[5:]


def _bind(code):
    code = (code or '').strip().upper().replace(' ', '')
    if not code: return b'\0' * 6
    return hashlib.sha256(('bind|' + code).encode()).digest()[:6]


def make_key(sk, name, days=0, code='', plan='pro', minutes=0):
    """Fabrique une clé (générateur seulement). days=0 : à vie."""
    nm = (name or 'Client').strip().encode('utf-8')[:24]
    kid = os.urandom(3)
    pl = {'pro': 1, 'standard': 0}.get(plan, 1)
    if minutes and int(minutes) > 0:                     # version 2 : expiration à la minute (clés de test courtes)
        iss = _now_min(); exp = iss + int(minutes)
        payload = struct.pack('<BBII', 2, pl, iss, exp) + _bind(code) + kid + bytes([len(nm)]) + nm
    else:                                                # version 1 : expiration au jour
        today = (datetime.date.today() - EPOCH).days
        exp = 0 if not days else today + int(days)
        payload = struct.pack('<BBHH', 1, pl, today, exp) + _bind(code) + kid + bytes([len(nm)]) + nm
    sig = sign(sk, payload)
    return PREFIX + base64.urlsafe_b64encode(payload + sig).decode().rstrip('=')


def read_key(key, pk=None, code=None, today=None):
    """Vérifie une clé. Renvoie un dict (ok, raison, client, fin…)."""
    pk = pk or PUBLIC_KEY
    k = ''.join((key or '').split())
    if not k.upper().startswith(PREFIX): return {'ok': False, 'reason': "Ce n'est pas une clé L1 Weapon Studio."}
    try:
        b = k[len(PREFIX):]; raw = base64.urlsafe_b64decode(b + '=' * (-len(b) % 4))
    except Exception:
        return {'ok': False, 'reason': 'Clé incomplète : recopie-la en entier.'}
    if len(raw) < 16 + 64: return {'ok': False, 'reason': 'Clé incomplète : recopie-la en entier.'}
    payload, sig = raw[:-64], raw[-64:]
    if not verify(pk, payload, sig): return {'ok': False, 'reason': 'Clé invalide.'}
    ver = payload[0]
    if ver == 2:                                         # granularité minute
        _, pl, iss, exp = struct.unpack_from('<BBII', payload, 0)
        bind = payload[10:16]; kid = payload[16:19].hex(); n = payload[19]; name = payload[20:20 + n].decode('utf-8', 'replace')
        iss_dt = EPOCH_DT + datetime.timedelta(minutes=iss); exp_dt = EPOCH_DT + datetime.timedelta(minutes=exp)
        info = {'name': name, 'plan': 'pro' if pl else 'standard', 'issued': iss_dt.astimezone().strftime('%Y-%m-%d %H:%M'),
                'id': kid, 'expires': exp_dt.astimezone().strftime('%Y-%m-%d %H:%M') if exp else None, 'bound': bind != b'\0' * 6}
        if info['bound'] and bind != _bind(code if code is not None else machine_code()):
            return {'ok': False, 'reason': "Cette clé est liée à un autre PC.", **info}
        left = exp - _now_min()
        if exp and left < 0:
            return {'ok': False, 'reason': 'Ta licence de test a expiré.', 'expired': True, **info}
        if exp: info['seconds_left'] = max(0, left * 60)
        return {'ok': True, **info}
    pl, iss, exp = struct.unpack_from('<BBHH', payload, 0)[1:]
    bind = payload[6:12]; kid = payload[12:15].hex(); n = payload[15]; name = payload[16:16 + n].decode('utf-8', 'replace')
    info = {'name': name, 'plan': 'pro' if pl else 'standard', 'issued': str(EPOCH + datetime.timedelta(days=iss)), 'id': kid,
            'expires': None if not exp else str(EPOCH + datetime.timedelta(days=exp)), 'bound': bind != b'\0' * 6}
    if info['bound'] and bind != _bind(code if code is not None else machine_code()):
        return {'ok': False, 'reason': "Cette clé est liée à un autre PC.", **info}
    today = today or datetime.date.today()
    if exp and (today - EPOCH).days > exp:
        return {'ok': False, 'reason': 'Ta licence a expiré le %s.' % (EPOCH + datetime.timedelta(days=exp)).strftime('%d/%m/%Y'), 'expired': True, **info}
    if exp:
        info['days_left'] = exp - (today - EPOCH).days; info['seconds_left'] = info['days_left'] * 86400
    return {'ok': True, **info}


# ---------------------------------------------------------------- licence enregistrée sur le PC
class Store:
    def __init__(self, folder):
        self.path = os.path.join(folder, 'licence.json')

    def load(self):
        try: return json.load(open(self.path, encoding='utf-8'))
        except Exception: return {}

    def save(self, key):
        d = self.load(); d['key'] = key; d['seen'] = max(d.get('seen', ''), str(datetime.date.today()))
        json.dump(d, open(self.path, 'w', encoding='utf-8'))

    def clear(self):
        try: os.remove(self.path)
        except OSError: pass

    def status(self):
        d = self.load(); key = d.get('key')
        if not key: return {'ok': False, 'reason': '', 'code': machine_code()}
        today = datetime.date.today(); seen = d.get('seen')
        # PC remis à une date passée pour prolonger une licence limitée
        if seen and str(today) < seen:
            try:
                if (datetime.date.fromisoformat(seen) - today).days > 1:
                    r = read_key(key)
                    if r.get('expires'): return {'ok': False, 'reason': "La date de ton PC est incorrecte : remets-la à l'heure.", 'code': machine_code()}
            except ValueError: pass
        r = read_key(key, today=today); r['code'] = machine_code()
        if r['ok'] and str(today) > (seen or ''):
            d['seen'] = str(today)
            try: json.dump(d, open(self.path, 'w', encoding='utf-8'))
            except OSError: pass
        return r
