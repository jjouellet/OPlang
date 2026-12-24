//! Lookup tables. Like lists, they never change after they are made.
use crate::{Buf, Ctx, List, Order, ToJson};
use std::cmp::Ordering;

/// Keys with their values, in the order in which the keys first came up. It is
/// searched by halving, not by hashing, so nobody can choose keys that make it slow.
#[derive(Clone, Copy)]
pub struct Map<'a, K, V> {
    items: &'a [(K, V)],
    /// Places in `items`, sorted by key.
    sorted: &'a [u32],
}

fn sorted<'a, K: Order, V>(cx: &Ctx<'a>, items: &[(K, V)]) -> &'a [u32] {
    let mut all = List::with_capacity_in(items.len(), cx.arena);
    all.extend(0..items.len() as u32);
    all.sort_by(|a, b| items[*a as usize].0.order(&items[*b as usize].0));
    all.into_bump_slice()
}

/// If a key comes up again, its last value counts.
pub fn map<'a, K: Order + Copy, V: Copy>(cx: &Ctx<'a>, items: &'a [(K, V)]) -> Map<'a, K, V> {
    let all = Map { items, sorted: sorted(cx, items) };
    let same = |a: u32, b: u32| items[a as usize].0.order(&items[b as usize].0) == Ordering::Equal;
    if !all.sorted.windows(2).any(|w| same(w[0], w[1])) {
        return all;
    }
    // Where each key came up first, and its last value.
    let mut kept = cx.list();
    for run in all.sorted.chunk_by(|a, b| same(*a, *b)) {
        let (first, last) = (run[0], run[run.len() - 1]);
        kept.push((first, (items[first as usize].0, items[last as usize].1)));
    }
    in_order(cx, kept)
}

/// Makes a list of all values that have the same key.
pub fn grouped<'a, K: Order + Copy, V: Copy>(cx: &Ctx<'a>, items: &'a [(K, V)]) -> Map<'a, K, &'a [V]> {
    let (order, mut groups) = (sorted(cx, items), cx.list());
    let mut all = List::with_capacity_in(items.len(), cx.arena);
    all.extend(order.iter().map(|i| items[*i as usize].1));
    let mut rest: &'a [V] = all.into_bump_slice();
    for run in order.chunk_by(|a, b| items[*a as usize].0.order(&items[*b as usize].0) == Ordering::Equal) {
        let group;
        (group, rest) = rest.split_at(run.len());
        groups.push((run[0], (items[run[0] as usize].0, group)));
    }
    in_order(cx, groups)
}

fn in_order<'a, K: Order + Copy, V: Copy>(cx: &Ctx<'a>, mut found: List<'a, (u32, (K, V))>) -> Map<'a, K, V> {
    found.sort_by_key(|f| f.0);
    let mut items = List::with_capacity_in(found.len(), cx.arena);
    items.extend(found.iter().map(|f| f.1));
    let items = items.into_bump_slice();
    Map { items, sorted: sorted(cx, items) }
}

impl<'a, K: Order + Copy, V: Copy> Map<'a, K, V> {
    pub fn get(&self, k: K) -> Option<V> {
        let at = self.sorted.binary_search_by(|i| self.items[*i as usize].0.order(&k)).ok()?;
        Some(self.items[self.sorted[at] as usize].1)
    }
    pub fn has(&self, k: K) -> bool {
        self.get(k).is_some()
    }
    pub fn iter(&self) -> std::slice::Iter<'a, (K, V)> {
        self.items.iter()
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn keys(&self, cx: &Ctx<'a>) -> &'a [K] {
        let mut l = List::with_capacity_in(self.items.len(), cx.arena);
        l.extend(self.items.iter().map(|x| x.0));
        l.into_bump_slice()
    }
    pub fn values(&self, cx: &Ctx<'a>) -> &'a [V] {
        let mut l = List::with_capacity_in(self.items.len(), cx.arena);
        l.extend(self.items.iter().map(|x| x.1));
        l.into_bump_slice()
    }
}

/// The order in which the keys were added makes no difference.
impl<K: Order, V: PartialEq> PartialEq for Map<'_, K, V> {
    fn eq(&self, o: &Self) -> bool {
        let both = self.sorted.iter().zip(o.sorted).map(|(a, b)| (&self.items[*a as usize], &o.items[*b as usize]));
        self.items.len() == o.items.len() && { both }.all(|(a, b)| a.0.order(&b.0) == Ordering::Equal && a.1 == b.1)
    }
}

impl<K: ToJson, V: ToJson> ToJson for Map<'_, K, V> {
    fn json(&self, o: &mut Buf, exact: bool) {
        o.push('{');
        for (i, (k, v)) in self.items.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            // In JSON every key is text, also a number. Always exact, because two
            // times in the same second would get the same name.
            let at = o.len();
            k.json(o, true);
            if !o[at..].starts_with('"') {
                o.insert(at, '"');
                o.push('"');
            }
            o.push(':');
            v.json(o, exact);
        }
        o.push('}');
    }
}
