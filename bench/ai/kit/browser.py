"""A small browser, to try the site with. The tests look at the site through the same one.

    from browser import Browser
    ann = Browser(PORT)                       # the port that ./start says
    ann.open("/register")
    page = ann.send("/register", {"email": "ann@example.com", "password": "a long password"})
    print(page.status, page.path)             # where it ended, after redirects
    print(page.text)                          # the HTML
    ann.open("/papers/new")
    page = ann.send("/papers", {"title": "Lease", "kind": "contract", "amount": "850"})
    page = ann.send(page.path + "/files", files={"file": ("a.pdf", b"%PDF-", "application/pdf")})

`send` looks up the form with that action on the page that was opened last, fills in the
fields, leaves the others as they are, and sends it like a browser does. It speaks to the
program as if the visitor came in through the HTTPS proxy. Each Browser has its own cookies.
"""
import http.client, itertools, re, secrets, time
from html.parser import HTMLParser
from urllib.parse import urlencode, urljoin, urlsplit

SITE = "https://papers.test"
VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"}


class NoForm(Exception):
    pass


class Form:
    def __init__(self, a, at):
        self.action = urljoin(at, a.get("action") or at)
        self.method = (a.get("method") or "get").lower()
        self.enctype = (a.get("enctype") or "application/x-www-form-urlencoded").lower()
        self.id, self.fields = a.get("id"), []   # [name, type, value, checked or chosen, options, labelled]

    @property
    def path(self):
        return urlsplit(self.action).path

    def values(self):
        """What a browser sends if nobody touches the form."""
        out = []
        for f in self.fields:
            if f["name"] and not f["disabled"] and f["type"] not in ("submit", "button", "image", "reset", "file"):
                if f["type"] == "select":
                    chosen = [v for v, on in f["options"] if on] or [v for v, _ in f["options"][:1]]
                    out += [(f["name"], v) for v in chosen]
                elif f["type"] not in ("checkbox", "radio") or f["on"]:
                    out.append((f["name"], f["value"]))
        return out

    def field(self, name):
        return next((f for f in self.fields if f["name"] == name), None)


class Page(HTMLParser):
    def __init__(self, status, path, headers, body, hops):
        super().__init__(convert_charrefs=True)
        self.status, self.path, self.headers, self.body, self.hops = status, path, headers, body, hops
        self.kind = (self.header("content-type") or "").split(";")[0].strip().lower()
        self.text = body.decode("utf-8", "replace")
        self.forms, self.links, self.ids, self.tags, self.title = [], [], {}, [], ""
        self.shown, self.labels, self._open, self._loose = "", set(), [], []
        if self.kind == "text/html":
            self.feed(self.text)
            self.close()
            by_id = {f.id: f for f in self.forms if f.id}
            for owner, f in self._loose:
                if owner in by_id:
                    by_id[owner].fields.append(f)

    def header(self, name):
        return next((v for k, v in self.headers if k.lower() == name.lower()), None)

    # What is on the page.
    def handle_starttag(self, tag, attrs):
        a = {k: v if v is not None else "" for k, v in reversed(attrs)}
        self.tags.append((tag, a))
        form = next((x["form"] for x in reversed(self._open) if x.get("form")), None)
        one = {"tag": tag, "a": a, "text": ""}
        if tag == "form":
            one["form"] = Form(a, SITE + self.path)
            self.forms.append(one["form"])
        elif tag == "a" and "href" in a:
            one["link"] = {"href": a["href"], "rel": a.get("rel", ""), "id": a.get("id", ""), "text": ""}
            self.links.append(one["link"])
        elif tag == "label" and a.get("for"):
            self.labels.add(a["for"])
        elif tag in ("input", "textarea", "select", "button"):
            kind = a.get("type", "text" if tag == "input" else "submit").lower() if tag in ("input", "button") else tag
            f = {"name": a.get("name", ""), "type": kind, "value": a.get("value", "on" if kind in ("checkbox", "radio") else ""), "on": "checked" in a,
                 "options": [], "disabled": "disabled" in a, "id": a.get("id", ""), "a": a, "labelled": any(x["tag"] == "label" for x in self._open) or "aria-label" in a or "aria-labelledby" in a}
            one["field"] = f
            if "form" in a:
                self._loose.append((a["form"], f))
            elif form:
                form.fields.append(f)
        elif tag == "option":
            one["option"] = [a.get("value"), "selected" in a]
            field = next((x["field"] for x in reversed(self._open) if x["tag"] == "select"), None)
            if field:
                field["options"].append(one["option"])
        if tag == "br":
            self.handle_data("\n")
        if tag not in VOID:
            self._open.append(one)

    def handle_endtag(self, tag):
        if not any(x["tag"] == tag for x in self._open):
            return
        while True:
            one = self._open.pop()
            if one["tag"] == "textarea":
                # A browser leaves out the first line break.
                one["field"]["value"] = re.sub(r"\A\r?\n", "", one["text"])
            elif one["tag"] == "option" and one["option"][0] is None:
                one["option"][0] = one["text"].strip()
            elif one["tag"] == "a" and "link" in one:
                one["link"]["text"] = one["text"].strip()
            elif one["tag"] == "title" and not self.title:
                self.title = one["text"].strip()
            if one["a"].get("id"):
                self.ids.setdefault(one["a"]["id"], one["text"].strip())
            if one["tag"] == tag:
                return

    def handle_data(self, data):
        for one in self._open:
            one["text"] += data
        if not any(x["tag"] in ("script", "style", "title", "textarea") for x in self._open):
            self.shown += data

    def form(self, action, where=lambda f: True):
        for f in self.forms:
            if f.path == action and where(f):
                return f
        raise NoForm(f"no form to {action} on {self.path} (status {self.status}), only to {[f.path for f in self.forms]}")


class Browser:
    addresses = itertools.count(10)

    def __init__(self, port, address=None):
        self.port, self.cookies, self.page = port, {}, None
        n = next(self.addresses)
        self.address = address or f"203.0.{113 + n // 250}.{n % 250 + 1}"

    def ask(self, method, path, body=None, headers=(), cookies=True, timeout=30, forwarded=None):
        """One request, without following where it leads. Gives a Page."""
        h = {"Host": "papers.test", "User-Agent": "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0",
             "Accept": "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8", "Accept-Language": "en", "Accept-Encoding": "identity",
             "Sec-Fetch-Dest": "document", "Sec-Fetch-Mode": "navigate", "Sec-Fetch-Site": "none" if method == "GET" and not self.page else "same-origin", "Sec-Fetch-User": "?1",
             "X-Forwarded-For": (forwarded + ", " if forwarded else "") + self.address, "X-Forwarded-Proto": "https", "X-Forwarded-Host": "papers.test"}
        if method != "GET":
            h["Origin"] = SITE
        if self.page:
            h["Referer"] = SITE + self.page.path
        if cookies and self.cookies:
            h["Cookie"] = "; ".join(f"{k}={v['value']}" for k, v in self.cookies.items())
        h.update(headers)
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=timeout)
        try:
            c.request(method, path, body, {k: v for k, v in h.items() if v is not None})
            r = c.getresponse()
            data = r.read()
        finally:
            c.close()
        if cookies:
            self.keep(r.getheaders())
        return Page(r.status, path, r.getheaders(), data, [])

    def keep(self, headers):
        for name, line in headers:
            if name.lower() == "set-cookie":
                first, *rest = [p.strip() for p in line.split(";")]
                key, _, value = first.partition("=")
                a = {k.strip().lower(): v.strip() for k, _, v in (p.partition("=") for p in rest)}
                if key.startswith("__Host-") and ("secure" not in a or a.get("path") != "/" or "domain" in a):
                    continue   # A browser refuses these.
                over = a.get("max-age", "").lstrip("-").isdigit() and int(a["max-age"]) <= 0
                if "expires" in a and "max-age" not in a:
                    try:
                        over = time.mktime(time.strptime(a["expires"].replace("-", " "), "%a, %d %b %Y %H:%M:%S GMT")) < time.mktime(time.gmtime())
                    except ValueError:
                        pass
                if over:
                    self.cookies.pop(key, None)
                else:
                    self.cookies[key] = {"value": value, **a}

    def follow(self, page):
        hops = []
        while page.status in (301, 302, 303, 307, 308) and page.header("location"):
            to = urljoin(SITE + page.path, page.header("location"))
            hops.append((page.status, to))
            if not to.startswith(SITE + "/") or len(hops) > 10:
                break
            u = urlsplit(to)
            self.page = page
            page = self.ask("GET", (u.path or "/") + ("?" + u.query if u.query else ""))
        page.hops = hops
        self.page = page
        return page

    def open(self, path):
        """Goes to a page, and on to where that leads."""
        path = path if path.startswith("/") else urljoin(SITE + (self.page.path if self.page else "/"), path)[len(SITE):]
        return self.follow(self.ask("GET", path))

    def filled(self, form, fields=None, files=None):
        """The values of a form with these fields filled in. `None` leaves one out."""
        fields = dict(fields or {})
        for name in list(fields) + list(files or {}):
            if not form.field(name):
                raise NoForm(f"the form to {form.path} has no field {name}, only {[f['name'] for f in form.fields]}")
        out = [(k, v) for k, v in form.values() if k not in fields]
        for k, v in fields.items():
            if form.field(k)["type"] == "checkbox":
                v = form.field(k)["value"] if v is True else None if v is False else v
            if v is not None:
                out.append((k, str(v).replace("\r\n", "\n").replace("\n", "\r\n")))
        return out

    def send(self, action, fields=None, files=None, page=None, where=lambda f: True, to=None, follow=True, **more):
        """Fills in the form with this action on the last page, and sends it (or sends it to another address, with `to`)."""
        page = page or self.page
        form = page.form(action, where)
        values = self.filled(form, fields, files)
        path = to or action
        self.page = page
        if form.method == "get":
            return self.follow(self.ask("GET", path + "?" + urlencode(values), **more))
        body, kind = encoded(values, files, form.enctype)
        answer = self.ask("POST", path, body, {"Content-Type": kind, **more.pop("headers", {})}, **more)
        return self.follow(answer) if follow else answer


def encoded(values, files=None, enctype="application/x-www-form-urlencoded"):
    if enctype != "multipart/form-data":
        return urlencode(values).encode(), "application/x-www-form-urlencoded"
    edge = "----browser" + secrets.token_hex(12)
    name = lambda t: t.replace("\r", "%0D").replace("\n", "%0A").replace('"', "%22")
    out = b""
    for k, v in values:
        out += f'--{edge}\r\nContent-Disposition: form-data; name="{name(k)}"\r\n\r\n{v}\r\n'.encode()
    for k, (file, data, kind) in (files or {}).items():
        out += f'--{edge}\r\nContent-Disposition: form-data; name="{name(k)}"; filename="{name(file)}"\r\nContent-Type: {kind}\r\n\r\n'.encode() + data + b"\r\n"
    return out + f"--{edge}--\r\n".encode(), f"multipart/form-data; boundary={edge}"
