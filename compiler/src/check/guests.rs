//! Scripts of others, in a cage, and frames that another site shows. A page can only
//! have those that are named here or in the program.

use super::*;

/// Sites that show something of theirs in a frame and need no script on the page: how
/// such an address begins, and what it is.
pub const FRAMES: [(&str, &str); 5] = [
    ("https://www.youtube-nocookie.com/embed/", "YouTube"),
    ("https://player.vimeo.com/video/", "Vimeo"),
    ("https://www.google.com/maps/embed", "Google Maps"),
    ("https://www.openstreetmap.org/export/embed.html", "OpenStreetMap"),
    ("https://open.spotify.com/embed/", "Spotify"),
];
/// The one that an address belongs to.
pub fn shown_by(first: &str) -> Option<(&'static str, &'static str)> {
    // What follows cannot go on with the same word, like `embedded`.
    FRAMES.into_iter().find(|f| first.strip_prefix(f.0).is_some_and(|r| f.0.ends_with('/') || r.is_empty() || r.starts_with(['?', '/'])))
}

/// Scripts for a cage that come with OPlang: the address, the name of its bytes in the
/// runtime, and what they are.
const READY: [(&str, &str, &[u8]); 3] = [
    ("/_op/chart.js", "READY_CHART", include_bytes!("../../../runtime/src/chart.js")),
    ("/_op/editor.js", "READY_EDITOR", include_bytes!("../../../runtime/src/editor.js")),
    ("/_op/map.js", "READY_MAP", include_bytes!("../../../runtime/src/map.js")),
];
/// What such an element can have, next to what only one of them has.
const COMMON: [&str; 6] = ["id", "class", "title", "hidden", "width", "height"];

impl<'p> Gen<'p> {
    pub(super) fn guests(&mut self) {
        let p = self.p;
        for (i, g) in p.guests.iter().enumerate() {
            if p.guests[..i].iter().any(|o| o.name == g.name) {
                self.err("OP102", format!("`{}` already exists.", g.name), g.s);
            }
            let (file, at) = &g.script;
            if file.starts_with("/_op/") {
                self.ready(g);
            } else if !self.files.iter().any(|f| f.path == *file && f.kind.starts_with("text/javascript")) {
                let all: Vec<_> = self.files.iter().filter(|f| f.kind.starts_with("text/javascript")).map(|f| f.path.as_str()).collect();
                let there = if all.is_empty() { "There are none there now.".into() } else { format!("There are: {}.", all.join(", ")) };
                self.err("OP503", format!("There is no script `public{file}`."), *at).help = Some(format!("Put its file in the folder `public`, and write where it is, like `\"/map.js\"`. {there}"));
            }
            if let Some((t, at)) = &g.takes {
                self.check_type(t, *at);
            }
            for (site, at) in &g.reaches {
                let whole = site.strip_prefix("https://").is_some_and(|h| {
                    let h = h.strip_prefix("*.").unwrap_or(h);
                    h.contains('.') && h.split('.').all(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
                });
                if !whole {
                    self.err("OP508", format!("`{site}` is not a site."), *at).help = Some("Write only `https://` and the name, like `\"https://tile.openstreetmap.org\"`, or `\"https://*.example.com\"` for all names under one.".into());
                }
            }
        }
    }

    /// Whether one that comes with OPlang gets what it can show.
    fn ready(&mut self, g: &'p Guest) {
        let (file, at) = &g.script;
        let (what, needs): (&str, &[(&str, bool)]) = match file.as_str() {
            "/_op/map.js" => ("a list of a type with `name: Text`, `lat: Float` and `lng: Float`", &[("name", false), ("lat", true), ("lng", true)]),
            "/_op/chart.js" => ("a list of a type with `label: Text` and `value: Int`, and `line: Text` for several lines", &[("label", false), ("value", true)]),
            "/_op/editor.js" => ("`Html`", &[]),
            _ => {
                let known: Vec<_> = READY.iter().map(|r| r.0.to_string()).collect();
                self.unknown("OP503", "script of OPlang", file, *at, &known);
                return;
            }
        };
        if let Some(at) = g.both {
            let how = if file == "/_op/map.js" { "is always light" } else { "is as dark as the page by itself" };
            self.err("OP508", format!("`{file}` {how}."), at).help = Some("Leave out `light and dark`. It is for a script of your own that has colors for both.".into());
        }
        let p = self.p;
        let fits = match g.takes.as_ref().map(|t| &t.0) {
            Some(Ty::Html) => needs.is_empty(),
            Some(Ty::List(t)) => matches!(&**t, Ty::Row(n) if !needs.is_empty() && p.tables.iter().any(|t| t.name == *n && needs.iter().all(|(name, number)| {
                t.cols.iter().any(|c| c.called() == *name && matches!(bare(&c.ty), Ty::Int | Ty::Float | Ty::Decimal(_)) == *number)
            }))),
            _ => false,
        };
        if !fits {
            self.err("OP508", format!("`{file}` takes {what}."), g.takes.as_ref().map_or(*at, |t| t.1)).help = Some("GUIDE.md has an example of each.".into());
        }
        if file == "/_op/map.js" && g.reaches.is_empty() {
            self.err("OP508", "A map needs a site for its pictures.", *at).help = Some("Add one after `takes`, like `reaches \"https://tile.openstreetmap.org\"`.".into());
        }
    }
    /// The address of its script, with the version.
    fn script(&self, g: &Guest) -> (String, String) {
        match READY.iter().find(|r| r.0 == g.script.0) {
            Some((path, _, data)) => (format!("{path}?v={}", version(data)), version(data)),
            None => (self.versioned(&g.script.0).unwrap_or_default(), self.files.iter().find(|f| f.path == g.script.0).map_or(String::new(), |f| f.version.clone())),
        }
    }
    /// For the server: all of them, and the files of those that come with OPlang.
    pub(super) fn guests_made(&self) -> (String, Vec<(String, String)>) {
        let all = self.p.guests.iter().map(|g| {
            let reach: Vec<_> = g.reaches.iter().map(|r| r.0.as_str()).collect();
            // A chart and an editor of OPlang have colors for both, and a map does not.
            let both = g.both.is_some() || ["/_op/chart.js", "/_op/editor.js"].contains(&g.script.0.as_str());
            format!("Guest {{ name: {:?}, script: {:?}, reach: {:?}, own: {}, both: {both} }}, ", g.name, self.script(g).0, reach.join(" "), g.own)
        }).collect();
        let used = READY.iter().filter(|r| self.p.guests.iter().any(|g| g.script.0 == r.0));
        let files = used.map(|(path, name, data)| (path.to_string(), format!("File {{ path: {path:?}, kind: \"text/javascript; charset=utf-8\", version: {:?}, data: rt::{name} }},\n", version(data)))).collect();
        (all, files)
    }

    /// `visits Visit keep 90 days`: the SQL for that table.
    pub(super) fn visits(&mut self) -> Option<String> {
        let (name, s, days) = self.p.visits.as_ref()?;
        let p = self.p;
        let Some(t) = p.tables.iter().find(|t| t.stored && t.name == *name) else {
            let known: Vec<_> = p.tables.iter().filter(|t| t.stored).map(|t| t.name.clone()).collect();
            self.unknown("OP101", "table", name, *s, &known);
            return None;
        };
        let has = |n: &str, ty: Ty, least: i64| t.cols.iter().any(|c| {
            let room = c.limits.max.as_ref().and_then(|m| m.replace('_', "").parse::<i64>().ok()).is_none_or(|m| m >= least);
            c.name == n && c.ty == ty && room && c.limits.min.is_none()
        });
        let columns = has("day", Ty::Date, 0) && has("page", Ty::Text, 200) && has("site", Ty::Text, 100) && has("device", Ty::Text, 10) && has("count", Ty::Int, i64::MAX);
        let together = t.uniques.iter().any(|u| {
            let mut all: Vec<_> = u.iter().map(|c| c.0.as_str()).collect();
            all.sort_unstable();
            all == ["day", "device", "page", "site"]
        });
        if t.theirs || t.key.kind != Kind::Number || t.cols.len() != 5 || !columns || !together {
            self.err("OP509", format!("Visits cannot be counted in `{name}`."), *s).help =
                Some(format!("It has to be `table {name} {{ day: Date page: Text max 200 site: Text max 100 device: Text max 10 count: Int unique .day, .page, .site, .device }}`."));
            return None;
        }
        let of = |n: &str| t.cols.iter().find(|c| c.name == n).map_or(String::new(), |c| format!("\"{}\"", c.called()));
        let ([day, page, site, device, count], sql) = (["day", "page", "site", "device", "count"].map(of), t.sql());
        let add = format!("INSERT INTO {sql} AS v ({day}, {page}, {site}, {device}, {count}) SELECT '1970-01-01'::date + d, left(p, 200), s, k, sum(n)::int8 FROM unnest($1::int4[], $2::text[], $3::text[], $4::text[], $5::int8[]) x(d, p, s, k, n) GROUP BY 1, 2, 3, 4 ORDER BY 1, 2, 3, 4 ON CONFLICT ({day}, {page}, {site}, {device}) DO UPDATE SET {count} = v.{count} + excluded.{count}");
        let tidy = format!("DELETE FROM {sql} WHERE {day} < (now() AT TIME ZONE 'UTC')::date - {days}");
        Some(format!("const VISITS: Option<rt::Visits> = Some(rt::Visits {{ add: {add:?}, tidy: {tidy:?} }});\n"))
    }

    /// Writes the attributes that both kinds share. Gives those that are left.
    #[allow(clippy::type_complexity, clippy::too_many_arguments)]
    fn framed(&mut self, what: &str, s: Span, attrs: &'p [(String, Span, Attr)], own: &[&str], o: &str, c: &mut String, lit: &mut String) -> HashMap<&'p str, (Span, &'p Attr)> {
        let mut rest = HashMap::new();
        for (n, ns, v) in attrs {
            if rest.insert(n.as_str(), (*ns, v)).is_some() {
                self.err("OP102", format!("`{n}` is set twice."), *ns);
            } else if COMMON.contains(&n.as_str()) || n.starts_with("aria-") {
                match v {
                    Attr::Flag => _ = write!(lit, " {n}"),
                    Attr::Str(parts) => {
                        _ = write!(lit, " {n}=\"");
                        self.attr_text(parts, *ns, o, c, lit);
                        lit.push('"');
                    }
                    Attr::Ex(e) if n != "hidden" => {
                        _ = write!(lit, " {n}=\"");
                        self.attr_value(e, o, c, lit);
                        lit.push('"');
                    }
                    Attr::Ex(e) => {
                        let v = self.want(e, &Ty::Bool);
                        flush(o, c, lit);
                        _ = writeln!(c, "if {v} {{ {o}.push_str(\" hidden\"); }}");
                    }
                }
            } else if !own.contains(&n.as_str()) {
                self.err("OP502", format!("<{what}> has no `{n}`."), *ns).help = Some(format!("It has {}, {}.", own.join(", "), COMMON.join(", ")));
            }
        }
        if !rest.contains_key("title") {
            self.err("OP505", format!("<{what}> needs a `title`, for people who cannot see it."), s).help = Some("Say what is in it, like `title=\"Map of our shops\"`.".into());
        }
        rest
    }

    /// `<guest is="map" title="Our shops" takes={places} name="place" value={place}/>`
    #[allow(clippy::too_many_arguments)]
    pub(super) fn guest(&mut self, s: Span, attrs: &'p [(String, Span, Attr)], kids: &'p [Node], o: &str, c: &mut String, lit: &mut String) {
        let p = self.p;
        if !kids.is_empty() {
            self.err("OP501", "<guest> cannot contain anything.", s).help = Some("Give it what it needs with `takes={...}`.".into());
        }
        lit.push_str("<iframe");
        let rest = self.framed("guest", s, attrs, &["is", "takes", "name", "value", "live"], o, c, lit);
        if let Some((at, v)) = rest.get("live") {
            if !matches!(v, Attr::Flag) {
                self.err("OP507", "`live` has no value.", *at).help = Some("Write only the word.".into());
            } else if !rest.contains_key("id") {
                self.err("OP507", "A part that changes by itself needs an `id`, to find it again in the new page.", *at).help = Some("Give it one that nothing else on the page has, like `id=\"map\"`.".into());
            }
            self.live = true;
            lit.push_str(" data-op-live");
        }
        let fixed = |v: &'p Attr| match v {
            Attr::Str(parts) => match &parts[..] {
                [Part::Lit(l)] => Some(l.as_str()),
                _ => None,
            },
            _ => None,
        };
        let is = rest.get("is").and_then(|v| fixed(v.1));
        let Some(is) = is else {
            self.err("OP508", "<guest> needs `is`, with the name of a `guest`.", s).help = Some("Declare one, like `guest map \"/map.js\" takes [Place]`, and write `<guest is=\"map\" .../>`.".into());
            return;
        };
        let Some(g) = p.guests.iter().find(|g| g.name == is) else {
            let known: Vec<_> = p.guests.iter().map(|g| g.name.clone()).collect();
            self.unknown("OP508", "guest", is, rest["is"].0, &known);
            return;
        };
        let version = self.script(g).1;
        // It does not hear at which address the page is: that can have a code in it.
        _ = write!(lit, " referrerpolicy=\"origin\" sandbox=\"allow-scripts{}\" src=\"", if g.own { " allow-same-origin allow-forms allow-popups" } else if g.script.0 == "/_op/map.js" { " allow-same-origin" } else { "" });
        flush(o, c, lit);
        _ = writeln!(c, "cx.live(); rt::guest(cx, &mut {o}, {is:?}, {:?}, {});", format!("{version}{}", super::version(CAGE)), g.own);
        lit.push('"');
        match (&g.takes, rest.get("takes")) {
            (Some((t, _)), Some((_, Attr::Ex(e)))) => {
                let v = self.want(e, t);
                // Of a page there is only the text, which nobody can use here for anything.
                if *t == Ty::Html {
                    self.clear(t, e.s);
                } else {
                    self.sendable(t, e.s);
                }
                _ = write!(lit, " data-op-takes=\"");
                flush(o, c, lit);
                _ = writeln!(c, "{{ let t = {v}; rt::put_json(cx, &mut {o}, t); }}");
                lit.push('"');
            }
            (Some((t, _)), _) => self.err("OP508", format!("`{is}` takes {}.", show(t)), s).help = Some("Give it that, like `takes={places}`.".into()),
            (None, Some((at, _))) => self.err("OP508", format!("`{is}` takes nothing."), *at).help = Some(format!("Say what it gets where it is declared, like `guest {is} \"{}\" takes [Place]`.", g.script.0)),
            (None, None) => lit.push_str(" data-op-takes=\"null\""),
        }
        lit.push_str("></iframe>");
        match (rest.get("name"), rest.get("value")) {
            (Some((_, v)), value) => {
                let Some(name) = fixed(v) else {
                    self.err("OP508", "The `name` of a field is written in place.", rest["name"].0);
                    return;
                };
                _ = write!(lit, "<input type=\"hidden\" data-op-given name=\"{}\" value=\"", escape(name));
                match value {
                    Some((at, Attr::Str(parts))) => self.attr_text(parts, *at, o, c, lit),
                    Some((_, Attr::Ex(e))) => self.attr_value(e, o, c, lit),
                    Some((at, Attr::Flag)) => _ = self.err("OP502", "`value` needs a value.", *at),
                    None => {}
                }
                lit.push_str("\">");
            }
            (None, Some((at, _))) => _ = self.err("OP508", "A `value` is for the field that this fills in, and that needs a `name`.", *at),
            (None, None) => {}
        }
    }

    /// `<iframe src="https://www.youtube-nocookie.com/embed/{id}" title="..."/>`
    #[allow(clippy::too_many_arguments)]
    pub(super) fn frame(&mut self, s: Span, attrs: &'p [(String, Span, Attr)], kids: &'p [Node], o: &str, c: &mut String, lit: &mut String) {
        if !kids.is_empty() {
            self.err("OP501", "<iframe> cannot contain anything.", s);
        }
        lit.push_str("<iframe");
        let rest = self.framed("iframe", s, attrs, &["src"], o, c, lit);
        let from = match rest.get("src") {
            Some((at, Attr::Str(parts))) => match parts.first() {
                Some(Part::Lit(l)) => shown_by(l).map(|f| (f, *at, parts)),
                _ => None,
            },
            _ => None,
        };
        let Some(((begins, _), at, parts)) = from else {
            let all: Vec<_> = FRAMES.iter().map(|f| format!("`{}` ({})", f.0, f.1)).collect();
            self.err("OP508", "Only some sites can be shown in a frame.", rest.get("src").map_or(s, |r| r.0)).help =
                Some(format!("The address is written in place and begins with one of these: {}. Link to others. For a script of someone else, declare a `guest`.", all.join(", ")));
            return;
        };
        self.frames.insert(site(begins, true).unwrap_or(begins).to_string());
        lit.push_str(" src=\"");
        self.link(parts, at, "GET", "src", o, c, lit);
        // It can only do things in its own frame. YouTube has to hear which site shows it.
        lit.push_str("\" sandbox=\"allow-scripts allow-same-origin allow-popups allow-popups-to-escape-sandbox allow-presentation\" allow=\"fullscreen; encrypted-media; picture-in-picture\" allowfullscreen loading=\"lazy\" referrerpolicy=\"strict-origin-when-cross-origin\"></iframe>");
    }
}
const CAGE: &[u8] = include_bytes!("../../../runtime/src/cage.js");
