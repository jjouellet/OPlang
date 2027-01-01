//! Texts for people who cannot see a page. What reads a page to them can only
//! say what a field, a button or a link is for if the page has words for that.
//!
//! A page is made of parts from everywhere: under a name, from a function, or
//! handed to one. So this first writes down where each part goes, and then works
//! out which fields end up without a label.

use super::*;

/// Where a part of a page goes.
#[derive(Clone, Copy)]
enum Spot {
    /// To what the route or the function gives itself.
    Out,
    /// Into this label.
    Label(usize),
    /// Under this name, so wherever that is used.
    Name(usize),
    /// To a function, which calls it by this name. And in which call.
    Given(usize, usize),
    /// Nowhere that anyone sees it, like a condition.
    Nowhere,
}
/// What a part of a page ends up in. It can be both, if it is there twice.
const LABEL: u8 = 1;
const NONE: u8 = 2;

/// Whether something has words in it, or could have. The other bits are for what
/// a function is given: it has words if that has.
const WORDS: u64 = 1;

struct Named {
    /// Where that name is used.
    at: Vec<Spot>,
    ends: u8,
    words: u64,
}
/// The id of a field, or what a label is for. `None` is a value that is not known
/// yet.
pub(super) type Id<'p> = Vec<Option<&'p str>>;
struct Field<'p> {
    what: &'p str,
    s: Span,
    at: Spot,
    id: Option<Id<'p>>,
    /// What to say about it as well.
    more: &'static str,
}
struct Label {
    words: bool,
    /// Where it is itself.
    at: Spot,
    /// How many fields there are in it for certain, up to this place.
    fields: usize,
}
/// What there is in a route or a function.
#[derive(Default)]
struct Body<'p> {
    fields: Vec<Field<'p>>,
    /// What the labels with words in them are for.
    about: Vec<Id<'p>>,
    /// Where these are in `calls`.
    calls: Vec<usize>,
}
/// A function, once it was looked at.
#[derive(Clone)]
struct Known {
    body: usize,
    words: u64,
    /// The names of what it is given.
    given: Rc<[usize]>,
    /// Whether it gives a part of a page, or something that has one in it.
    page: bool,
}
struct Pages<'a, 'p> {
    g: &'a mut Gen<'p>,
    /// Fields of a `type` that can have a page in them.
    holds: HashSet<&'p str>,
    names: Vec<Named>,
    /// Those that can be used now.
    scope: Names<'p, usize>,
    labels: Vec<Label>,
    /// Which body each call leads to, and where what it gives goes.
    calls: Vec<(usize, Spot)>,
    funcs: HashMap<&'p str, Known>,
    bodies: Vec<Body<'p>>,
    /// Which of them is looked at now, and whether what it gives has words.
    now: usize,
    words: u64,
}

fn attr<'a>(attrs: &'a [(String, Span, Attr)], name: &str) -> Option<&'a Attr> {
    attrs.iter().find(|a| a.0 == name).map(|a| &a.2)
}
/// Whether an attribute is there and not empty.
fn given(attrs: &[(String, Span, Attr)], name: &str) -> bool {
    attr(attrs, name).is_some_and(|a| match a {
        Attr::Flag => false,
        Attr::Ex(e) => literal(e).is_none_or(|l| !l.trim().is_empty()),
        Attr::Str(parts) => parts.iter().any(|p| if let Part::Lit(l) = p { !l.trim().is_empty() } else { true }),
    })
}
/// The value of an attribute, if it is written in place.
fn fixed_attr<'a>(attrs: &'a [(String, Span, Attr)], name: &str) -> Option<&'a str> {
    match &id_in(attrs, name)?[..] {
        [Some(l)] => Some(l),
        _ => None,
    }
}
pub(super) fn id_in<'a>(attrs: &'a [(String, Span, Attr)], name: &str) -> Option<Id<'a>> {
    let parts = |all: &'a [Part]| all.iter().map(|p| if let Part::Lit(l) = p { Some(l.as_str()) } else { None }).collect();
    match attr(attrs, name)? {
        Attr::Flag => None,
        Attr::Str(all) => Some(parts(all)),
        Attr::Ex(Expr { k: E::Str(all), .. }) => Some(parts(all)),
        Attr::Ex(_) => Some(vec![None]),
    }
}
/// Attributes that say what something is, also without words on the page.
fn told(attrs: &[(String, Span, Attr)]) -> bool {
    ["aria-label", "aria-labelledby", "title"].iter().any(|n| given(attrs, n))
}
/// Whether two ids can be the same. What they start and end with has to fit.
pub(super) fn may_match(a: &Id, b: &Id) -> bool {
    let fits = |x: Option<&Option<&str>>, y: Option<&Option<&str>>, starts: fn(&str, &str) -> bool| {
        let (x, y) = (x.copied().flatten().unwrap_or(""), y.copied().flatten().unwrap_or(""));
        starts(x, y) || starts(y, x)
    };
    match (&a[..], &b[..]) {
        ([Some(x)], [Some(y)]) => x == y,
        _ => fits(a.first(), b.first(), |x, y| x.starts_with(y)) && fits(a.last(), b.last(), |x, y| x.ends_with(y)),
    }
}

impl<'p> Gen<'p> {
    /// Looks for inputs that suggest something from a list that is nowhere.
    pub(super) fn suggested(&mut self) {
        let (wanted, there) = std::mem::take(&mut self.lists);
        let known: Vec<String> = there.iter().filter_map(|id| if let [Some(id)] = id[..] { Some(id.into()) } else { None }).collect();
        for (list, s) in wanted {
            if !there.iter().any(|id| may_match(id, &vec![Some(list)])) {
                let help = closest(list, &known).map_or(format!("Put `<datalist id=\"{list}\"><option value=\"Ghent\"/></datalist>` on the page, with an `option` for each value."), |n| format!("Did you mean `{n}`?"));
                self.err("OP502", format!("There is no `<datalist>` with the id `{list}`."), s).help = Some(help);
            }
        }
        let (wanted, there) = std::mem::take(&mut self.copies);
        let known: Vec<String> = there.iter().filter_map(|id| if let [Some(id)] = id[..] { Some(id.into()) } else { None }).collect();
        for (id, s) in wanted {
            if !there.iter().any(|t| may_match(t, &id)) {
                let id: String = id.iter().map(|p| p.unwrap_or("{...}")).collect();
                self.err("OP502", format!("Nothing has the id `{id}`, so there is nothing to copy."), s).help =
                    Some(closest(&id, &known).map_or(format!("Give it to what the button copies, like `<code id=\"{id}\">`."), |n| format!("Did you mean `{n}`?")));
            }
        }
    }
    /// Looks for fields, buttons and links without words, in the whole program.
    pub(super) fn spoken(&mut self) {
        let (p, functions) = (self.p, self.ordered.clone());
        let types = p.tables.iter().filter(|t| !t.stored);
        let holds = types.flat_map(|t| &t.cols).filter(|c| self.has_page(&c.ty)).map(|c| c.name.as_str()).collect();
        let mut all = Pages {
            g: self,
            holds,
            names: vec![],
            scope: Names::default(),
            labels: vec![],
            calls: vec![],
            funcs: HashMap::new(),
            bodies: vec![],
            now: 0,
            words: 0,
        };
        functions.iter().for_each(|f| all.function(f));
        for r in &p.routes {
            all.body(|me| me.block(&r.body));
        }
        // Pages start at the routes and jobs, and at functions that nothing calls.
        let mut called = vec![false; all.bodies.len()];
        all.calls.iter().for_each(|c| called[c.0] = true);
        let starts: Vec<usize> = (0..called.len()).filter(|b| functions.get(*b).is_none_or(|f| f.job.is_some()) || !called[*b]).collect();
        let bare = |b: usize| all.bodies[b].fields.iter().filter(|f| all.ends(f.at) & NONE != 0);
        let named = |about: &[Id], f: &Field| f.id.as_ref().is_some_and(|id| about.iter().any(|a| may_match(a, id)));
        let mut found = vec![];
        let mut left: HashMap<usize, Vec<&Field>> = HashMap::new();
        for b in all.reach(starts.clone()) {
            for f in bare(b).filter(|f| !named(&all.bodies[b].about, f)) {
                if f.id.is_some() { left.entry(b).or_default().push(f) } else { found.push((f.what, f.s, f.more)) }
            }
        }
        // The label for an id can also be elsewhere on the page. It has to be on
        // each page that has the field.
        for start in starts {
            if left.is_empty() {
                break;
            }
            let there = all.reach(vec![start]);
            let open: Vec<usize> = there.iter().copied().filter(|b| left.contains_key(b)).collect();
            if open.is_empty() {
                continue;
            }
            let about: Vec<Id> = there.into_iter().flat_map(|b| all.bodies[b].about.iter().cloned()).collect();
            for b in open {
                let (fine, bad): (Vec<_>, Vec<_>) = left.remove(&b).unwrap_or_default().into_iter().partition(|f| named(&about, f));
                found.extend(bad.into_iter().map(|f| (f.what, f.s, f.more)));
                if !fine.is_empty() {
                    left.insert(b, fine);
                }
            }
        }
        for (what, s, more) in found {
            all.g.err("OP505", format!("This <{what}> has no label, for people who cannot see it."), s).help =
                Some(format!("Put it in one, like `<label>Title <input name=\"title\"/></label>`. If the page has no room for it, use `aria-label=\"Title\"`.{more}"));
        }
    }
    /// Whether a value of this type is a part of a page, or a record that can have
    /// one in it.
    fn has_page(&self, mut t: &Ty) -> bool {
        while let Ty::Opt(of) | Ty::List(of) | Ty::Map(_, of) = t {
            t = of;
        }
        *t == Ty::Html || matches!(t, Ty::Row(n) if self.table(n).is_some_and(|t| !t.stored))
    }
}

impl<'p> Pages<'_, 'p> {
    // ---- where everything goes ----------------------------------------------

    /// Works out what each name ends up in, from this one on.
    fn settle(&mut self, first: usize) {
        let mut again = true;
        while again {
            again = false;
            // Names are used after they are made, so mostly once is enough.
            for n in (first..self.names.len()).rev() {
                // One that is not used is left where it is.
                let none = if self.names[n].at.is_empty() { NONE } else { 0 };
                let ends = self.names[n].at.iter().fold(none, |all, s| all | self.ends(*s));
                again |= ends != self.names[n].ends;
                self.names[n].ends = ends;
            }
        }
    }
    fn ends(&self, at: Spot) -> u8 {
        match at {
            Spot::Out => NONE,
            Spot::Label(l) if self.labels[l].words => LABEL,
            Spot::Label(l) => self.ends(self.labels[l].at),
            Spot::Name(n) => self.names[n].ends,
            Spot::Given(n, call) => {
                let there = self.names[n].ends;
                there & LABEL | if there & NONE == 0 { 0 } else { self.ends(self.calls[call].1) }
            }
            Spot::Nowhere => 0,
        }
    }
    /// These, and all that they call where that is not in a label.
    fn reach(&self, start: Vec<usize>) -> Vec<usize> {
        let (mut seen, mut all, mut at) = (start.iter().copied().collect::<HashSet<_>>(), start, 0);
        while at < all.len() {
            for (to, spot) in self.bodies[all[at]].calls.iter().map(|c| self.calls[*c]) {
                if self.ends(spot) & NONE != 0 && seen.insert(to) {
                    all.push(to);
                }
            }
            at += 1;
        }
        all
    }

    // ---- the program --------------------------------------------------------

    /// Looks at one route or function, and gives the names of what it is given.
    fn body<X>(&mut self, look: impl FnOnce(&mut Self) -> X) -> X {
        let first = self.names.len();
        self.now = self.bodies.len();
        self.bodies.push(Body::default());
        self.words = 0;
        self.scope.enter();
        let x = look(self);
        self.scope.leave();
        self.settle(first);
        x
    }
    fn function(&mut self, f: &'p Func) {
        let given = self.body(|me| {
            let given = f.params.iter().zip(1..).map(|((n, ..), i)| me.name(n, if i < 64 { 1 << i } else { WORDS })).collect();
            me.block(&f.body);
            given
        });
        let page = self.g.has_page(&f.ret);
        self.funcs.insert(&f.name, Known { body: self.now, words: self.words, given, page });
    }
    fn new_name(&mut self) -> usize {
        self.names.push(Named { at: vec![], ends: 0, words: WORDS });
        self.names.len() - 1
    }
    fn name(&mut self, name: &'p str, words: u64) -> usize {
        let n = self.new_name();
        self.names[n].words = words;
        self.scope.add(name, n);
        n
    }
    /// A name for a value, which goes to where the name is used.
    fn bind(&mut self, names: impl Iterator<Item = &'p str>, e: &'p Expr) -> usize {
        let n = self.new_name();
        self.names[n].words = self.value(e, Spot::Name(n));
        names.for_each(|name| self.scope.add(name, n));
        n
    }
    fn scoped<X>(&mut self, look: impl FnOnce(&mut Self) -> X) -> X {
        self.scope.enter();
        let x = look(self);
        self.scope.leave();
        x
    }
    fn block(&mut self, body: &'p [Stmt]) {
        self.scoped(|me| body.iter().for_each(|s| me.stmt(s)));
    }
    fn stmt(&mut self, s: &'p Stmt) {
        match s {
            Stmt::Let { name, e, var, .. } => {
                let n = self.bind([name.as_str()].into_iter(), e);
                // What can change later says nothing.
                if *var {
                    self.names[n].words = WORDS;
                }
            }
            Stmt::Rows(..) => {}
            Stmt::Set(name, _, e) => {
                let at = self.scope.find(name).map_or(Spot::Out, |n| Spot::Name(*n));
                self.value(e, at);
            }
            Stmt::If(all, no) => {
                all.iter().for_each(|(c, yes)| self.cond(c, |me| me.block(yes)));
                self.block(no);
            }
            Stmt::For(l, body) => self.turn(std::slice::from_ref(l), |me| me.block(body)),
            Stmt::Return(_, Some(e)) => self.words |= self.value(e, Spot::Out),
            Stmt::Return(_, None) => {}
            Stmt::Ex(e) => _ = self.value(e, Spot::Out),
        }
    }
    fn cond<X>(&mut self, c: &'p Cond, yes: impl FnOnce(&mut Self) -> X) -> X {
        self.scoped(|me| {
            match c {
                Cond::If(e) => _ = me.value(e, Spot::Nowhere),
                Cond::Let(name, _, e) => _ = me.bind([name.as_str()].into_iter(), e),
            }
            yes(me)
        })
    }
    fn turn<X>(&mut self, all: &'p [Loop], each: impl FnOnce(&mut Self) -> X) -> X {
        self.scoped(|me| {
            // The first of two names is a key, and that is no page.
            all.iter().for_each(|l| _ = me.bind(l.names.iter().map(|n| n.0.as_str()), &l.over));
            each(me)
        })
    }

    /// Looks at the pages in a value that goes to `at`. Gives whether it has words.
    fn value(&mut self, e: &'p Expr, at: Spot) -> u64 {
        match &e.k {
            E::Html(all) => self.nodes(all, at),
            E::Xml(_) => WORDS,
            E::None => 0,
            E::Str(_) if literal(e).is_some_and(|l| l.trim().is_empty()) => 0,
            E::Name(n) => match self.scope.find(n).copied() {
                Some(n) => {
                    self.names[n].at.push(at);
                    self.names[n].words
                }
                None => WORDS,
            },
            E::Try(e) => self.value(e, at),
            E::Field(on, n, _) => {
                // `tab.name` does not show the page that is in there too.
                self.value(on, if self.holds.contains(n.as_str()) { at } else { Spot::Nowhere });
                WORDS
            }
            E::Bin(Op::Else, a, b) => self.value(a, at) | self.value(b, at),
            E::List(all) => all.iter().fold(0, |w, e| w | self.value(e, at)),
            E::If(all, no) => self.one_of(at, all.iter().map(|(c, yes)| (Some(c), yes)).chain([(None, &**no)]), |me, e| me.value(e, at)),
            E::Match(on, arms) => {
                self.value(on, Spot::Nowhere);
                self.one_of(at, arms.iter().map(|a| (None, &a.2)), |me, e| me.value(e, at))
            }
            E::Comp(c) => self.turn(&c.turns, |me| {
                c.key.iter().chain(&c.cond).chain(&c.group).chain(c.order.iter().map(|o| &o.0)).for_each(|e| _ = me.value(e, Spot::Nowhere));
                me.value(&c.value, at)
            }),
            E::Holds(_, c) => self.turn(&c.turns, |me| {
                c.cond.iter().chain([&c.value]).for_each(|e| _ = me.value(e, Spot::Nowhere));
                WORDS
            }),
            E::Call(f, args) => match &f.k {
                E::Name(n) => self.call(n, args, at),
                E::Field(on, m, _) => {
                    // `fields.len()` shows none of them.
                    self.value(on, if m == "len" || m == "is_empty" { Spot::Nowhere } else { at });
                    args.iter().for_each(|a| _ = self.value(a, at));
                    WORDS
                }
                _ => WORDS,
            },
            _ => {
                crate::walk::expr_if(e, &mut |x| {
                    let whole = std::ptr::eq(x, e);
                    if !whole {
                        self.value(x, at);
                    }
                    whole
                });
                WORDS
            }
        }
    }
    fn call(&mut self, n: &str, args: &'p [Expr], at: Spot) -> u64 {
        let Some(known) = self.funcs.get(n).cloned() else {
            // `page(title, body)`, or another reply.
            args.iter().for_each(|a| _ = self.value(a, at));
            return WORDS;
        };
        let call = self.calls.len();
        // One that gives something else can still send a page to someone.
        self.calls.push((known.body, if known.page { at } else { Spot::Out }));
        self.bodies[self.now].calls.push(call);
        let mut words = known.words & WORDS;
        for (i, a) in args.iter().enumerate() {
            let it = self.value(a, known.given.get(i).map_or(Spot::Nowhere, |n| Spot::Given(*n, call)));
            if known.words.checked_shr(i as u32 + 1).unwrap_or(0) & 1 != 0 {
                words |= it;
            }
        }
        words
    }

    // ---- pages --------------------------------------------------------------

    /// Looks at parts of which only one is there. So each of them can have the
    /// first field of a label.
    fn one_of<X: ?Sized + 'p>(&mut self, at: Spot, all: impl Iterator<Item = (Option<&'p Cond>, &'p X)>, look: impl Fn(&mut Self, &'p X) -> u64) -> u64 {
        let before = self.fields_in(at);
        let (mut words, mut least) = (0, usize::MAX);
        for (c, x) in all {
            self.set_fields(at, before);
            words |= match c {
                Some(c) => self.cond(c, |me| look(me, x)),
                None => look(self, x),
            };
            least = least.min(self.fields_in(at));
        }
        self.set_fields(at, least);
        words
    }
    fn fields_in(&self, at: Spot) -> usize {
        if let Spot::Label(l) = at { self.labels[l].fields } else { 0 }
    }
    fn set_fields(&mut self, at: Spot, n: usize) {
        if let Spot::Label(l) = at {
            self.labels[l].fields = n;
        }
    }
    /// Whether there are words in this. A picture says what its `alt` does.
    fn nodes(&mut self, all: &'p [Node], at: Spot) -> u64 {
        all.iter().fold(0, |words, n| words | match n {
            Node::Text(t) => if t.replace("&nbsp;", " ").trim().is_empty() { 0 } else { WORDS },
            Node::Ex(e) => self.value(e, at),
            Node::For(l, kids) => {
                // In the next turn, there was one already.
                let before = self.fields_in(at);
                self.set_fields(at, before.max(1));
                let words = self.turn(std::slice::from_ref(l), |me| me.nodes(kids, at));
                if self.fields_in(at) == before.max(1) {
                    self.set_fields(at, before);
                }
                words
            }
            Node::If(all, no) => self.one_of(at, all.iter().map(|(c, yes)| (Some(c), &yes[..])).chain([(None, &no[..])]), |me, nodes| me.nodes(nodes, at)),
            Node::Elem { name, s, attrs, kids } => self.element(name, *s, attrs, kids, at),
        })
    }
    fn element(&mut self, name: &'p str, s: Span, attrs: &'p [(String, Span, Attr)], kids: &'p [Node], at: Spot) -> u64 {
        let told = told(attrs);
        let words = match name {
            "label" => {
                let label = self.labels.len();
                self.labels.push(Label { words: false, at, fields: 0 });
                let words = self.nodes(kids, Spot::Label(label));
                if words != 0 {
                    self.labels[label].words = true;
                    self.bodies[self.now].about.extend(id_in(attrs, "for"));
                }
                words
            }
            "input" | "select" | "textarea" => {
                self.nodes(kids, at);
                let kind = if name == "input" { fixed_attr(attrs, "type").unwrap_or("text") } else { "" };
                let mut more = if given(attrs, "placeholder") { " A `placeholder` is not enough, because it goes away when they type." } else { "" };
                let mut at = at;
                if let (Spot::Label(l), true) = (at, kind != "hidden") {
                    let label = &mut self.labels[l];
                    label.fields += 1;
                    if label.fields > 1 {
                        (at, more) = (label.at, " A `<label>` is only for the first field in it.");
                    }
                }
                match kind {
                    // These are not there for anyone, or say themselves what they do.
                    "hidden" | "submit" | "reset" => {}
                    "image" | "button" if ["alt", "value"].iter().any(|n| given(attrs, n)) => {}
                    _ if told => {}
                    _ => self.bodies[self.now].fields.push(Field { what: name, s, at, id: id_in(attrs, "id"), more }),
                }
                // What is in a field is not what it is called.
                0
            }
            "button" => {
                let words = self.nodes(kids, at);
                if words == 0 && !told {
                    self.wordless("button", "does", s);
                }
                // What a button next to a field says is not what that is called.
                if let Spot::Label(_) = at { 0 } else { words }
            }
            "a" => {
                let words = self.nodes(kids, at);
                if words == 0 && !told && attr(attrs, "href").is_some() {
                    self.wordless("link", "leads to", s);
                }
                words
            }
            "img" => if given(attrs, "alt") { WORDS } else { 0 },
            _ => self.nodes(kids, at),
        };
        if fixed_attr(attrs, "aria-hidden") == Some("true") {
            0
        } else if told {
            WORDS
        } else {
            words
        }
    }
    fn wordless(&mut self, what: &str, does: &str, s: Span) {
        self.g.err("OP505", format!("This {what} has no text, so people who cannot see it do not know what it {does}."), s).help =
            Some("Write it inside, or as `aria-label=\"Search\"`. For a picture in there, `alt` says it.".into());
    }
}
