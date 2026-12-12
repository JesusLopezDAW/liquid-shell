"""Servicio local de uso de Claude para liquid-shell.

- Lee las transcripciones de Claude Code (~/.claude/projects/**/*.jsonl): tokens por día, proyecto
  y modelo, y la semana del plan.
- Consulta los límites del plan (sesión 5 h, semana, restablecimientos gratis) a Anthropic con el
  inicio de sesión de Claude Code (~/.claude/.credentials.json) y lo renueva cuando caduca.
- Sirve todo como JSON solo en 127.0.0.1:47815 (nada sale del PC salvo la consulta a Anthropic).
- Guarda los últimos límites buenos para mostrarlos al arrancar o si Anthropic pide esperar.
"""
import json, os, glob, time
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer

ROOT = os.path.join(os.path.expanduser("~"), ".claude", "projects")
PORT = 47815
_cache = {"t": 0, "data": None}

def _plan_week_start(now):
    """Inicio de la semana del plan (reinicio semanal - 7 días); si no se sabe, hace 6 días a las 0:00."""
    try:
        ra = ((_lim.get("data") or {}).get("week") or {}).get("resetsAt")
        if ra:
            end = datetime.fromisoformat(ra.replace("Z", "+00:00")).astimezone()
            start = end - timedelta(days=7)
            if start <= now:
                return start
    except Exception:
        pass
    d = now.date() - timedelta(days=6)
    return datetime(d.year, d.month, d.day).astimezone()

_DOW = ["L", "M", "X", "J", "V", "S", "D"]

def _project(cwd, path):
    """Nombre del proyecto: la carpeta en la que se abrió la sesión (Claude Code guarda cada
    proyecto en ~/.claude/projects/<ruta con guiones>). Así `vidrio\\src` cuenta como vidrio, y
    una sesión que empezó en un espacio temporal y luego se movió, también."""
    import re
    folder = os.path.relpath(path, ROOT).split(os.sep)[0]
    if "scratch-workspaces" in folder:
        return "Espacio temporal"
    p = (cwd or "").rstrip("\\/")
    while p:
        if re.sub(r"[^A-Za-z0-9]", "-", p).lower() == folder.lower():
            return os.path.basename(p) or p
        parent = os.path.dirname(p)
        if parent == p:
            break
        p = parent
    # La sesión se movió de carpeta: el final de la carpeta guardada es el proyecto.
    return folder.rsplit("-", 1)[-1] or "?"


def scan():
    now = datetime.now().astimezone()
    today = now.date()
    week_start = today - timedelta(days=6)
    # Semana del plan: 7 tramos de 24 h desde el último reinicio semanal.
    wstart = _plan_week_start(now)
    pw = [{"t": 0, "msgs": 0, "models": {}, "projects": {}} for _ in range(7)]
    seen = set()
    tot = {"today": {"in": 0, "out": 0, "cache": 0, "msgs": 0}, "week": {"in": 0, "out": 0, "cache": 0, "msgs": 0}}
    days = {(week_start + timedelta(days=i)).isoformat(): 0 for i in range(7)}
    # Detalle por día: respuestas, tokens por modelo y por proyecto.
    detail = {k: {"msgs": 0, "models": {}, "projects": {}} for k in days}
    models = {}
    sessions_today = set()
    cutoff = time.time() - 8 * 86400
    for path in glob.glob(os.path.join(ROOT, "**", "*.jsonl"), recursive=True):
        try:
            if os.path.getmtime(path) < cutoff:
                continue
            with open(path, "r", encoding="utf-8", errors="ignore") as fh:
                for line in fh:
                    if '"usage"' not in line:
                        continue
                    try:
                        o = json.loads(line)
                    except Exception:
                        continue
                    msg = o.get("message") or {}
                    u = msg.get("usage")
                    ts = o.get("timestamp")
                    if not u or not ts:
                        continue
                    key = (msg.get("id"), o.get("requestId"))
                    if key != (None, None):
                        if key in seen:
                            continue
                        seen.add(key)
                    try:
                        dt = datetime.fromisoformat(ts.replace("Z", "+00:00")).astimezone()
                        d = dt.date()
                    except Exception:
                        continue
                    bi = int((dt - wstart).total_seconds() // 86400)
                    if 0 <= bi < 7:
                        _i = int(u.get("input_tokens") or 0) + int(u.get("output_tokens") or 0)
                        b = pw[bi]
                        b["t"] += _i; b["msgs"] += 1
                        _m = (msg.get("model") or "?").replace("claude-", "")
                        b["models"][_m] = b["models"].get(_m, 0) + _i
                        _p = _project(o.get("cwd"), path)
                        b["projects"][_p] = b["projects"].get(_p, 0) + _i
                    if d < week_start or d > today:
                        continue
                    i = int(u.get("input_tokens") or 0)
                    out = int(u.get("output_tokens") or 0)
                    c = int(u.get("cache_creation_input_tokens") or 0) + int(u.get("cache_read_input_tokens") or 0)
                    for k in (["week", "today"] if d == today else ["week"]):
                        tot[k]["in"] += i; tot[k]["out"] += out; tot[k]["cache"] += c; tot[k]["msgs"] += 1
                    days[d.isoformat()] = days.get(d.isoformat(), 0) + i + out
                    dd = detail.setdefault(d.isoformat(), {"msgs": 0, "models": {}, "projects": {}})
                    dd["msgs"] += 1
                    mname = (msg.get("model") or "?").replace("claude-", "")
                    dd["models"][mname] = dd["models"].get(mname, 0) + i + out
                    proj = _project(o.get("cwd"), path)
                    dd["projects"][proj] = dd["projects"].get(proj, 0) + i + out
                    if d == today:
                        m = msg.get("model") or "?"
                        models[m] = models.get(m, 0) + i + out
                        sessions_today.add(path)
        except Exception:
            continue
    def top(dct, n):
        return sorted(([a, b] for a, b in dct.items()), key=lambda x: -x[1])[:n]
    plan_days = []
    wk = {"t": 0, "msgs": 0, "models": {}, "projects": {}}
    for i, b in enumerate(pw):
        st = wstart + timedelta(days=i)
        plan_days.append({
            "d": st.strftime("%Y-%m-%d"), "from": st.isoformat(), "dow": _DOW[st.weekday()],
            "label": f"{_DOW[st.weekday()]} {st.strftime('%H:%M')}",
            "future": st > now, "current": st <= now < st + timedelta(days=1),
            "t": b["t"], "msgs": b["msgs"], "models": top(b["models"], 4), "projects": top(b["projects"], 5),
        })
        wk["t"] += b["t"]; wk["msgs"] += b["msgs"]
        for k, v in b["models"].items(): wk["models"][k] = wk["models"].get(k, 0) + v
        for k, v in b["projects"].items(): wk["projects"][k] = wk["projects"].get(k, 0) + v
    return {
        "planWeek": {"start": wstart.isoformat(), "days": plan_days,
                     "total": {"t": wk["t"], "msgs": wk["msgs"], "models": top(wk["models"], 4), "projects": top(wk["projects"], 5)}},
        "updated": now.strftime("%H:%M"),
        "today": tot["today"], "week": tot["week"],
        "sessionsToday": len(sessions_today),
        "days": [
            {
                "d": k, "t": v, "msgs": detail.get(k, {}).get("msgs", 0),
                "models": sorted(([a, b] for a, b in detail.get(k, {}).get("models", {}).items()), key=lambda x: -x[1])[:4],
                "projects": sorted(([a, b] for a, b in detail.get(k, {}).get("projects", {}).items()), key=lambda x: -x[1])[:5],
            }
            for k, v in sorted(days.items())
        ],
        "models": sorted(([k, v] for k, v in models.items()), key=lambda x: -x[1])[:4],
    }

# --- Límites del plan (sesión de 5 h y semanal), consultados a Anthropic con el login de Claude Code ---
import urllib.request, urllib.error

CRED = os.path.join(os.path.expanduser("~"), ".claude", ".credentials.json")
_lim = {"t": 0, "data": None}
# Últimos límites buenos, guardados en disco: se muestran al arrancar el PC y si Anthropic
# pide esperar (429) o no hay conexión.
_LAST = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ultimos_limites.json")
_good = {"data": None}
try:
    with open(_LAST, "r", encoding="utf-8") as _fh:
        _good["data"] = json.load(_fh)
except Exception:
    pass

# Renovación del token (igual que hace Claude Code): guarda el resultado en el mismo archivo
_CLIENT_ID = "9d1c250a-e61b-44d9-88ed-5944d1962f5e"
_TOKEN_URLS = ["https://console.anthropic.com/v1/oauth/token", "https://platform.claude.com/v1/oauth/token"]
_refresh_state = {"last_fail": 0, "last_error": None}

def _refresh_token():
    if time.time() - _refresh_state["last_fail"] < 1800:
        raise RuntimeError(_refresh_state["last_error"] or "renovación fallida, reintento más tarde")
    with open(CRED, "r", encoding="utf-8") as fh:
        full = json.load(fh)
    oauth = full.get("claudeAiOauth") or {}
    rt = oauth.get("refreshToken")
    if not rt:
        raise RuntimeError("no hay token de renovación")
    payload = json.dumps({"grant_type": "refresh_token", "refresh_token": rt, "client_id": _CLIENT_ID}).encode()
    last = None
    for url in _TOKEN_URLS:
        try:
            req = urllib.request.Request(url, data=payload, method="POST", headers={
                "Content-Type": "application/json", "User-Agent": "claude-usage-dock"})
            with urllib.request.urlopen(req, timeout=15) as r:
                tok = json.loads(r.read().decode("utf-8"))
            if not tok.get("access_token"):
                raise RuntimeError("respuesta sin token")
            bak = CRED + ".bak-liquid-shell"
            if not os.path.exists(bak):
                with open(bak, "w", encoding="utf-8") as fh:
                    json.dump(full, fh)
            oauth["accessToken"] = tok["access_token"]
            if tok.get("refresh_token"):
                oauth["refreshToken"] = tok["refresh_token"]
            if tok.get("expires_in"):
                oauth["expiresAt"] = int((time.time() + float(tok["expires_in"])) * 1000)
            full["claudeAiOauth"] = oauth
            tmp = CRED + ".tmp-liquid-shell"
            with open(tmp, "w", encoding="utf-8") as fh:
                json.dump(full, fh)
            os.replace(tmp, CRED)
            _refresh_state.update(last_fail=0, last_error=None)
            return oauth["accessToken"]
        except urllib.error.HTTPError as e:
            try:
                _eb = json.loads(e.read().decode("utf-8", "ignore"))
                _why = str(_eb.get("error") or _eb.get("error_description") or (_eb.get("error", {}) if isinstance(_eb.get("error"), dict) else ""))[:60]
            except Exception:
                _why = ""
            last = f"renovación rechazada ({e.code} {_why})"
            if e.code in (400, 401, 403):
                break
        except Exception as e:
            last = "renovación: " + str(e)[:60]
    _refresh_state.update(last_fail=time.time(), last_error=last)
    raise RuntimeError(last)

def _usage_request(token):
    # cedar_ember=1 añade los restablecimientos gratis (mismo método que OpenTokenUsage).
    req = urllib.request.Request("https://api.anthropic.com/api/oauth/usage?cedar_ember=1", headers={
        "Authorization": "Bearer " + token,
        "anthropic-beta": "oauth-2025-04-20",
        "Content-Type": "application/json",
        "User-Agent": "claude-usage-dock",
    })
    with urllib.request.urlopen(req, timeout=10) as r:
        return json.loads(r.read().decode("utf-8"))

def limits():
    # Anthropic permite unas 30 consultas por hora con un mismo login: una cada 5 min basta.
    if _lim["data"] is not None and time.time() - _lim["t"] < 300:
        return _lim["data"]
    out = {"session": None, "week": None, "weekOpus": None, "plan": None, "error": None}
    try:
        with open(CRED, "r", encoding="utf-8") as fh:
            oauth = json.load(fh).get("claudeAiOauth") or {}
        token = oauth.get("accessToken")
        out["plan"] = oauth.get("subscriptionType")
        if not token:
            raise RuntimeError("sin sesión de Claude Code")
        exp = oauth.get("expiresAt")
        if exp and float(exp) / 1000 < time.time() + 60:
            token = _refresh_token()
        try:
            body = _usage_request(token)
        except urllib.error.HTTPError as e:
            if e.code != 401:
                raise
            body = _usage_request(_refresh_token())
        now = datetime.now(timezone.utc)
        def pick(k, hours):
            v = body.get(k)
            if not (isinstance(v, dict) and v.get("utilization") is not None):
                return None
            pct = float(v.get("utilization_precise") or v["utilization"])
            res = v.get("resets_at") or ""
            d = {"pct": round(pct), "resetsAt": res, "resetsTxt": _reset_txt(res, k != "five_hour"),
                 "etaTxt": None, "projected": None}
            # Ritmo medio desde que empezó la ventana -> cuándo llegarías al 100 %.
            try:
                end = datetime.fromisoformat(res.replace("Z", "+00:00"))
                start = end - timedelta(hours=hours)
                elapsed = (now - start).total_seconds()
                left = (end - now).total_seconds()
                if pct > 0.5 and elapsed > 600:
                    rate = pct / elapsed  # % por segundo
                    to_full = (100.0 - pct) / rate
                    if to_full < left:
                        d["etaTxt"] = _reset_txt((now + timedelta(seconds=to_full)).isoformat(), hours > 5)
                    else:
                        d["projected"] = round(min(100.0, pct + rate * left))
            except Exception:
                pass
            return d
        out["session"], out["week"] = pick("five_hour", 5), pick("seven_day", 168)
        out["weekOpus"] = pick("seven_day_opus", 168)
        # Límites semanales por modelo (p. ej. "Fable 69 %").
        out["scoped"] = [
            {"name": ((l.get("scope") or {}).get("model") or {}).get("display_name") or "Modelo", "pct": round(float(l.get("percent") or 0))}
            for l in (body.get("limits") or []) if l.get("kind") == "weekly_scoped"
        ]
        # Reparto del uso semanal por producto (Claude Code, chats, Cowork...).
        out["breakdown"] = [
            {"name": r.get("display_name") or r.get("key"), "pct": round(float(r.get("percent_of_limit") or 0))}
            for r in ((body.get("seven_day_breakdown") or {}).get("rows") or []) if (r.get("percent_of_limit") or 0) > 0
        ]
        # Restablecimientos gratis (cedar_ember.grants): cuántos quedan, de qué tipo y cuándo caducan.
        _MESES = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"]
        resets = []
        ce = body.get("cedar_ember") or {}
        for g in (ce.get("grants") or []) if isinstance(ce, dict) else []:
            if not isinstance(g, dict):
                continue
            st = str(g.get("status") or g.get("state") or "").lower()
            if st in ("spent", "expired", "paused", "unusable", "used") or g.get("unusable") or g.get("is_usable") is False:
                continue
            n = g.get("resets_left")
            if n is None:
                n = g.get("count", 1)
            try:
                n = int(n)
            except Exception:
                n = 1
            if n <= 0:
                continue
            clears = g.get("clears") or []
            clears = [str(c) for c in clears] if isinstance(clears, list) else [str(clears)]
            typ = str(g.get("type") or "").lower()
            if g.get("gives_back_weekly"):
                name = "Fable"
            elif typ == "session":
                name = "Sesión 5 h"
            elif typ == "weekly":
                name = "Semana"
            elif typ == "full":
                name = "Completo"
            elif clears:
                five = "five_hour" in clears
                name = "Completo" if five and len(clears) > 1 else ("Sesión 5 h" if five else "Semana")
            else:
                name = "Restablecimiento"
            exp = ""
            try:
                e = datetime.fromisoformat(str(g.get("ends_at")).replace("Z", "+00:00")).astimezone()
                exp = f"{e.day} {_MESES[e.month - 1]} {e.year}"
            except Exception:
                pass
            resets.append({"name": name, "count": n, "expires": exp})
        out["resets"] = resets
        # Diagnóstico: forma de cada restablecimiento (solo nombres de campo y valores cortos).
        out["resetsRaw"] = {
            "keys": sorted(ce.keys()) if isinstance(ce, dict) else None,
            "exhausted": ce.get("exhausted") if isinstance(ce, dict) else None,
            "grants": [
                {k: (v if isinstance(v, (int, float, bool)) or (isinstance(v, str) and len(v) < 40) or isinstance(v, list) else type(v).__name__) for k, v in g.items()}
                for g in ((ce.get("grants") or []) if isinstance(ce, dict) else []) if isinstance(g, dict)
            ][:6],
        }
        # Créditos de uso extra (se gastan al llegar al límite del plan).
        ex = body.get("extra_usage") or {}
        sp = body.get("spend") or {}
        used = (sp.get("used") or {})
        amount = (used.get("amount_minor") or 0) / (10 ** (used.get("exponent") or 2))
        cur = used.get("currency") or "USD"
        bal = sp.get("balance")
        parts = ["activados" if ex.get("is_enabled") else "desactivados", f"gastado {amount:.2f} {cur}".replace(".", ",")]
        if ex.get("monthly_limit"):
            parts.append(f"tope mensual {ex['monthly_limit']}")
        if isinstance(bal, dict) and bal.get("amount_minor") is not None:
            parts.append(f"saldo {bal['amount_minor'] / (10 ** (bal.get('exponent') or 2)):.2f} {bal.get('currency') or cur}".replace(".", ","))
        out["creditsTxt"] = "Créditos extra: " + " · ".join(parts)
        if out["session"] is None and out["week"] is None:
            out["error"] = "la respuesta no trae porcentajes"
    except FileNotFoundError:
        out["error"] = "no se encuentra el login de Claude Code"
    except urllib.error.HTTPError as e:
        out["error"] = f"Anthropic respondió {e.code}"
        if e.code == 429:
            try:
                wait = int(e.headers.get("Retry-After") or 0)
            except Exception:
                wait = 0
            out["retry"] = max(wait, 300)
    except Exception as e:
        out["error"] = str(e)[:80]
    if out["error"] and _good["data"]:
        # Mejor los últimos datos buenos que nada; se reintenta más tarde.
        keep = dict(_good["data"])
        keep["stale"] = out["error"]
        retry = out.get("retry", 120)
        _lim.update(t=time.time() - 300 + retry, data=keep)
        return keep
    if not out["error"]:
        out["at"] = datetime.now().strftime("%H:%M")
        _good["data"] = out
        try:
            tmp = _LAST + ".tmp"
            with open(tmp, "w", encoding="utf-8") as fh:
                json.dump(out, fh, ensure_ascii=False)
            os.replace(tmp, _LAST)
        except Exception:
            pass
    _lim.update(t=time.time(), data=out)
    return out

def _reset_txt(iso, with_day=False):
    try:
        d = datetime.fromisoformat(iso.replace("Z", "+00:00")).astimezone()
        days = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"]
        return (days[d.weekday()] + " " if with_day else "") + d.strftime("%H:%M")
    except Exception:
        return "?"

class H(BaseHTTPRequestHandler):
    def do_GET(self):
        if time.time() - _cache["t"] > 30 or _cache["data"] is None:
            _l = limits(); _d = scan(); _d["limits"] = _l; _cache["data"] = json.dumps(_d).encode()
            _cache["t"] = time.time()
        self.send_response(200)
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Content-Type", "application/json")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(_cache["data"])
    def log_message(self, *a):
        pass


# --- Icono de bandeja con el resumen (lo lee el botón de Claude del dock) ---
import ctypes, threading
from ctypes import wintypes as wt

_u32 = ctypes.windll.user32
_sh = ctypes.windll.shell32
LRESULT = ctypes.c_ssize_t
WNDPROC = ctypes.WINFUNCTYPE(LRESULT, wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM)
_u32.DefWindowProcW.restype = LRESULT
_u32.DefWindowProcW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
_u32.CreateWindowExW.restype = wt.HWND
_u32.LoadIconW.restype = wt.HICON

class WNDCLASSW(ctypes.Structure):
    _fields_ = [("style", wt.UINT), ("lpfnWndProc", WNDPROC), ("cbClsExtra", ctypes.c_int), ("cbWndExtra", ctypes.c_int),
                ("hInstance", wt.HINSTANCE), ("hIcon", wt.HICON), ("hCursor", wt.HANDLE), ("hbrBackground", wt.HBRUSH),
                ("lpszMenuName", wt.LPCWSTR), ("lpszClassName", wt.LPCWSTR)]

class NOTIFYICONDATAW(ctypes.Structure):
    _fields_ = [("cbSize", wt.DWORD), ("hWnd", wt.HWND), ("uID", wt.UINT), ("uFlags", wt.UINT), ("uCallbackMessage", wt.UINT),
                ("hIcon", wt.HICON), ("szTip", ctypes.c_wchar * 128), ("dwState", wt.DWORD), ("dwStateMask", wt.DWORD),
                ("szInfo", ctypes.c_wchar * 256), ("uVersion", wt.UINT), ("szInfoTitle", ctypes.c_wchar * 64),
                ("dwInfoFlags", wt.DWORD), ("guidItem", ctypes.c_byte * 16), ("hBalloonIcon", wt.HICON)]

NIM_ADD, NIM_MODIFY = 0, 1
NIF_MESSAGE, NIF_ICON, NIF_TIP = 1, 2, 4
_WM_TRAY = 0x0400 + 20
_taskbar_created = _u32.RegisterWindowMessageW("TaskbarCreated")
_state = {"hwnd": None, "nid": None}

def _fmt(n):
    return f"{n/1e6:.1f}M" if n >= 1e6 else (f"{round(n/1e3)}k" if n >= 1e3 else str(n))

def _tip():
    try:
        d = scan()
        t = d["today"]
        L = limits()
        lines = ["Claude Code"]
        if L.get("session"):
            lines.append(f"Sesión 5h: {L['session']['pct']}% · reinicia {_reset_txt(L['session']['resetsAt'])}")
        if L.get("week"):
            lines.append(f"Semana: {L['week']['pct']}% · reinicia {_reset_txt(L['week']['resetsAt'], True)}")
        if L.get("error") and not (L.get("session") or L.get("week")):
            lines.append("Límites: " + L["error"][:40])
        lines.append(f"Hoy: {_fmt(t['in'] + t['out'])} tokens · {t['msgs']} resp.")
        txt = "\n".join(lines)
    except Exception:
        txt = "Claude Code\nSin datos"
    return txt[:127]

def _apply(msg):
    nid = _state["nid"]
    nid.szTip = _tip()
    if not _sh.Shell_NotifyIconW(msg, ctypes.byref(nid)) and msg == NIM_MODIFY:
        _sh.Shell_NotifyIconW(NIM_ADD, ctypes.byref(nid))

@WNDPROC
def _wndproc(hwnd, msg, wp, lp):
    if msg == _taskbar_created and _state["nid"] is not None:
        _apply(NIM_ADD)
        return 0
    return _u32.DefWindowProcW(hwnd, msg, wp, lp)

def _tray_thread():
    hinst = ctypes.windll.kernel32.GetModuleHandleW(None)
    wc = WNDCLASSW()
    wc.lpfnWndProc = _wndproc
    wc.hInstance = hinst
    wc.lpszClassName = "ClaudeUsageLiquidShellTray"
    _u32.RegisterClassW(ctypes.byref(wc))
    hwnd = _u32.CreateWindowExW(0, wc.lpszClassName, "Claude usage", 0, 0, 0, 0, 0, None, None, hinst, None)
    nid = NOTIFYICONDATAW()
    nid.cbSize = ctypes.sizeof(NOTIFYICONDATAW)
    nid.hWnd = hwnd
    nid.uID = 1
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP
    nid.uCallbackMessage = _WM_TRAY
    nid.hIcon = _u32.LoadIconW(None, ctypes.c_void_p(32512))
    _state.update(hwnd=hwnd, nid=nid)
    _apply(NIM_ADD)
    def tick():
        while True:
            time.sleep(60)
            _apply(NIM_MODIFY)
    threading.Thread(target=tick, daemon=True).start()
    msg = wt.MSG()
    while _u32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
        _u32.TranslateMessage(ctypes.byref(msg))
        _u32.DispatchMessageW(ctypes.byref(msg))

if __name__ == "__main__":
    # El icono de bandeja solo lo usaba Seelen (leía el texto del icono). liquid-shell pide los datos
    # por HTTP, así que ya no hace falta: se activa con CLAUDE_USAGE_TRAY=1.
    if os.environ.get("CLAUDE_USAGE_TRAY") == "1":
        threading.Thread(target=_tray_thread, daemon=True).start()
    HTTPServer(("127.0.0.1", PORT), H).serve_forever()
