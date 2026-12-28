//! DOM: плоская арена узлов.
use std::{borrow::Cow, cell::RefCell, collections::{HashMap, HashSet}, sync::Arc};
pub type Id = u32;

/// Имена из правил страницы: seen — встречаются вообще, far — влияют на соседей и предков (+, ~, :has), has — стоят внутри :has
#[derive(Debug, Clone, Default)]
pub struct Sens { pub seen: HashSet<u32>, pub far: HashSet<u32>, /// стоят на предке: перемена касается и потомков
    /// и на чём эти правила стоят в итоге: имя целевого элемента, 0 — на любом
    pub deep: HashMap<u32, Vec<u32>>, /// цель разбираемого сейчас селектора
    pub aim: u32, pub has: HashSet<u32>, pub loose: bool, pub empty: bool, pub rules: Vec<HasRule> }
/// Правило с :has: на ком стоит, смотрит ли на соседей, от каких имён зависит (loose — от любых)
#[derive(Debug, Clone)]
pub struct HasRule { pub host: crate::css::Compound, pub side: bool, pub names: HashSet<u32>, pub loose: bool, /// стоит на самом элементе селектора, а не на его предке
    pub own: bool, /// само условие :has, без остального
    pub test: crate::css::Compound, /// от него зависят соседи; от него зависят потомки
    pub far: bool, pub deep: bool, pub aim: u32 }
/// Число вместо имени: 0 — тег, 1 — id, 2 — класс, 3 — атрибут, 4 — прочее
pub fn mark(k: u8, s: &str) -> u32 { s.bytes().fold((0x811c9dc5 ^ k as u32).wrapping_mul(0x01000193), |h, b| (h ^ b as u32).wrapping_mul(0x01000193)) }

#[derive(Debug, Clone)]
pub enum Data {
    Document,
    Element { tag: Box<str>, attrs: Vec<(Box<str>, Box<str>)>, id: Box<str>, classes: Vec<Box<str>> },
    Text(String), Comment(String),
    /// Отдельное дерево: DocumentFragment, содержимое template, второй документ
    Fragment,
    /// Удалённый узел: номер можно занять снова
    Free,
}

#[derive(Debug, Clone)]
pub struct Node { pub parent: Id, pub children: Vec<Id>, pub data: Data }

#[derive(Debug, Clone)]
pub struct Dom { /// есть ли на странице contenteditable
    pub edits: bool, pub nodes: Vec<Node>, pub quirks: bool, /// растёт при любом изменении
    pub ver: u64, /// растёт, когда меняются <style> и <link>
    pub css: u64, pub free: Vec<Id>, /// цепочки предков: под курсором, под нажатой кнопкой, в фокусе
    pub chain: [Vec<Id>; 3], /// теневые деревья: хозяин → корень (true — закрытое) и обратно
    pub shadow: HashMap<Id, (Id, bool)>, pub hosts: HashMap<Id, Id>, /// имена своих элементов, уже описанных скриптом
    pub defined: HashSet<Box<str>>, /// размеры кадра у <video>
    pub film: HashMap<Id, (f32, f32)>, /// какие ветки изменились: версии от и до, корень ветки (NONE — на стили не влияет). Пропуск в версиях — изменилось неизвестно что
    pub log: Vec<(u64, u64, Id, u8)>, pub sens: RefCell<Arc<Sens>>, /// корни документов XML: регистр имён в них значим
    pub xml: HashSet<Id>, /// :has, которые пора проверить заново (номер правила, узел), и прежние ответы
    /// узлы, у которых с прошлой вёрстки менялось содержимое; None — неизвестно, верстать всё
    pub wet: RefCell<Option<HashSet<Id>>>, pub asks: RefCell<Vec<(u32, Id)>>, pub said: RefCell<HashMap<Id, Vec<(u32, bool)>>> }

pub const NONE: Id = u32::MAX;
pub const STATE: u8 = 0; pub const OWN: u8 = 1; pub const DEEP: u8 = 2;

impl Dom {
    pub fn new() -> Dom { Dom { edits: false, film: HashMap::new(), nodes: vec![Node { parent: NONE, children: vec![], data: Data::Document }], quirks: false, ver: 1, css: 1, free: vec![], chain: Default::default(), shadow: Default::default(), defined: Default::default(), log: vec![], sens: Default::default(), hosts: Default::default(), xml: Default::default(), wet: Default::default(), asks: Default::default(), said: Default::default() } }
    pub fn create(&mut self, data: Data) -> Id { if let Data::Element { attrs, .. } = &data { self.edits |= attrs.iter().any(|a| &*a.0 == "contenteditable"); } let n = Node { parent: NONE, children: vec![], data }; if let Some(i) = self.free.pop() { self.nodes[i as usize] = n; return i; } self.nodes.push(n); (self.nodes.len() - 1) as Id }
    pub fn element(&mut self, tag: &str, mut attrs: Vec<(Box<str>, Box<str>)>) -> Id {
        let mut seen = std::collections::HashSet::new();
        attrs.retain(|(k, _)| seen.insert(k.clone()));
        let get = |n: &str| attrs.iter().find(|a| &*a.0 == n).map(|a| &*a.1).unwrap_or("");
        let id = get("id").into();
        let classes = get("class").split_ascii_whitespace().map(Into::into).collect();
        self.create(Data::Element { tag: tag.into(), attrs, id, classes })
    }
    pub fn is_css(&self, n: Id) -> bool { matches!(self.tag(n), "style" | "link") }
    pub fn has_css(&self, n: Id) -> bool { self.is_css(n) || self.shadow.contains_key(&n) || self.children(n).iter().any(|&c| self.has_css(c)) }
    fn touch(&mut self, p: Id, c: Id) { self.changed(p, &[c]); }
    /// Изменилась ветка r (NONE — только текст или то, чего нет в правилах)
    pub fn hit(&mut self, r: Id) { self.mark(r, DEEP); }
    /// То же, но известно, насколько глубоко: вся ветка (DEEP), сам узел (OWN) или только наведение и нажатие на нём (STATE)
    pub fn mark(&mut self, r: Id, k: u8) { self.ver += 1; if let Some(l) = self.log.last_mut() { if l.1 + 1 == self.ver && l.2 == r { l.1 = self.ver; l.3 = l.3.max(k); return; } } if self.log.len() > 8000 { self.log.clear(); } self.log.push((self.ver, self.ver, r, k)); }
    /// У p появились или пропали дети l
    pub fn changed(&mut self, p: Id, l: &[Id]) {
        if self.is_css(p) || l.iter().any(|&c| self.has_css(c)) { self.css += 1; }
        if self.wet.get_mut().is_some() { if self.shadow.contains_key(&p) || l.iter().any(|&c| self.sprite(c, false)) { *self.wet.get_mut() = None; } else { self.soak(p); } }
        let s = self.sens.borrow().clone(); let r = if self.hosts.is_empty() { p } else { self.hosts.get(&self.root_of(p)).copied().unwrap_or(p) };
        // Соседям важно, пуст ли элемент
        let r = if s.empty && self.children(p).len() <= l.len() { self.above(r) } else { r }; self.hit(r);
        if s.loose || !s.has.is_empty() && l.iter().any(|&c| self.holds(c, &s.has)) { self.reach(p, &s, |d, h| l.iter().any(|&c| d.holds(c, &h.names))); }
    }
    /// Содержимое n изменилось: готовая вёрстка его и предков не годится
    pub fn soak(&mut self, n: Id) { let n = self.hosts.get(&n).copied().unwrap_or(n); let w = self.wet.get_mut(); if let Some(s) = w { if s.len() > 20_000 { *w = None; } else { s.insert(n); } } }
    /// Есть ли в ветке заготовки SVG, на которые ссылается <use> откуда угодно
    fn sprite(&self, n: Id, svg: bool) -> bool { let Data::Element { tag, id, .. } = &self.node(n).data else { return false }; let svg = svg || &**tag == "svg"; svg && !id.is_empty() || &**tag == "symbol" || self.children(n).iter().any(|&c| self.sprite(c, svg)) }
    fn above(&self, n: Id) -> Id { match self.parent(n) { None => n, Some(p) => self.hosts.get(&p).copied().unwrap_or(p) } }
    /// Правила :has: перемена внутри n может поменять вид предка, а с ним — и его соседей
    fn reach(&mut self, n: Id, s: &Sens, hit: impl Fn(&Dom, &HasRule) -> bool) {
        let l = self.line(Some(n)); if !self.live(n) { let mut m = self.said.borrow_mut(); if !m.is_empty() { for a in l { m.remove(&a); for c in self.children(a) { m.remove(c); } } } return; } let mut top = None;
        for (k, h) in s.rules.iter().enumerate() { if !(h.loose || hit(self, h)) { continue; }
            // Изменился ли сам ответ :has, выяснится перед пересчётом стилей
            if !h.side { for &a in &l { if h.host.matches(self, a) { self.asks.borrow_mut().push((k as u32, a)); } else if let Some(v) = self.said.borrow_mut().get_mut(&a) { v.retain(|x| x.0 != k as u32); } } continue; }
            // Условие смотрит на соседей: спросим самих предков и всех, кто стоит рядом с ними
            let near: Vec<Id> = l.iter().copied().chain(l.iter().flat_map(|&a| self.children(a)).copied()).filter(|&a| self.is_element(a)).take(601).collect(); if near.len() <= 600 { for a in near { if h.host.matches(self, a) { self.asks.borrow_mut().push((k as u32, a)); } else if let Some(v) = self.said.borrow_mut().get_mut(&a) { v.retain(|x| x.0 != k as u32); } } continue; }
            if let Some(i) = l.iter().rposition(|&a| h.host.matches(self, a) || h.side && self.children(a).iter().any(|&c| h.host.matches(self, c))) { top = top.max(Some(i)); } }
        if let Some(i) = top { let r = self.above(l[i]); self.hit(r); }
    }
    /// У n поменялось то, что названо в m
    pub fn alter(&mut self, n: Id, m: &[u32], s: &Sens, own: bool) { let far = m.iter().any(|x| s.far.contains(x)); if !own { self.alter_at(n, m, s, far, DEEP, &[0]); return; } let mut a: Vec<u32> = m.iter().filter_map(|x| s.deep.get(x)).flatten().copied().collect(); a.sort_unstable(); a.dedup(); self.alter_at(n, m, s, far, OWN, &a); }
    /// Перемена на n касается его самого (k) и потомков с именами из a. Их ищем сразу: обычно это единицы, а вся ветка — тысячи узлов
    fn aim(&mut self, n: Id, k: u8, a: &[u32]) {
        if k == DEEP || a.contains(&0) { return self.mark(n, DEEP); } let l = if a.is_empty() { Some(vec![]) } else { let mut l = vec![]; self.aimed(n, a, &mut l); (l.len() <= 1200).then_some(l) }; match l { Some(l) => { self.mark(n, k); for c in l { self.mark(c, k); } } None => self.mark(n, DEEP) } }
    /// Потомки с именами из a
    pub fn aimed(&self, n: Id, a: &[u32], o: &mut Vec<Id>) {
        let any = a.contains(&0); let mut w = vec![n]; while let Some(x) = w.pop() { if x != n && self.is_element(x) && (any || self.named(x, a)) { o.push(x); } w.extend(&self.nodes[x as usize].children); if !self.hosts.is_empty() { if let Some(r) = self.shadow.get(&x) { w.push(r.0); } } } }
    pub fn named(&self, n: Id, m: &[u32]) -> bool { let Data::Element { tag, attrs, id, classes } = &self.node(n).data else { return false }; m.contains(&mark(0, tag)) || !id.is_empty() && m.contains(&mark(1, id)) || classes.iter().any(|c| m.contains(&mark(2, c))) || attrs.iter().any(|a| m.contains(&mark(3, &a.0))) }
    /// far — правила смотрят и на следующих соседей
    pub fn alter_at(&mut self, n: Id, m: &[u32], s: &Sens, far: bool, k: u8, a: &[u32]) {
        self.aim(n, k, a); if far { let l: Option<Vec<Id>> = self.parent(n).map(|p| self.children(p).iter().copied().skip_while(|&c| c != n).skip(1).filter(|&c| self.is_element(c)).take(65).collect()); match l { Some(l) if l.len() < 65 => for c in l { self.aim(c, k, a); }, _ => { let r = self.above(n); self.hit(r); } } }
        self.asked(n, m, s); }
    pub fn asked(&mut self, n: Id, m: &[u32], s: &Sens) { if m.iter().any(|x| s.has.contains(x)) { self.reach(n, s, |_, h| m.iter().any(|x| h.names.contains(x))); } }
    /// Узлы, у которых ответ :has действительно стал другим
    fn settle(&self) -> Vec<(Id, u8)> {
        let mut q = std::mem::take(&mut *self.asks.borrow_mut()); if q.is_empty() { return vec![]; } let _p = crate::perf("вопросы :has"); q.sort_unstable(); q.dedup(); let s = self.sens.borrow().clone(); let mut o = vec![]; let mut m = self.said.borrow_mut();
        for (k, a) in q { let Some(h) = s.rules.get(k as usize) else { continue }; if !self.is_element(a) { continue; } let new = h.test.matches(self, a); let v = m.entry(a).or_default(); match v.iter_mut().find(|x| x.0 == k) { Some(x) if x.1 == new => continue, Some(x) => x.1 = new, None => v.push((k, new)) }
            if h.far { o.push((self.above(a), DEEP)); } else if !h.deep { o.push((a, OWN)); } else { let mut l = vec![]; if h.aim != 0 { self.aimed(a, &[h.aim], &mut l); } match (h.aim != 0 && l.len() <= 1200).then_some(l) { Some(l) => { o.push((a, OWN)); o.extend(l.into_iter().map(|c| (c, OWN))); } None => o.push((a, DEEP)) } } } o
    }
    /// Правила страницы сменились
    pub fn resens(&self, s: Sens) { self.asks.borrow_mut().clear(); self.said.borrow_mut().clear(); *self.sens.borrow_mut() = Arc::new(s); }
    fn holds(&self, n: Id, m: &HashSet<u32>) -> bool { let Data::Element { tag, attrs, id, classes } = &self.node(n).data else { return false }; m.contains(&mark(0, tag)) || m.contains(&mark(1, id)) || classes.iter().any(|c| m.contains(&mark(2, c))) || attrs.iter().any(|a| m.contains(&mark(3, &a.0))) || self.children(n).iter().any(|&c| self.holds(c, m)) }
    /// Ветки, изменившиеся с версии v; None — неизвестно, считать всё заново
    pub fn since(&self, v: u64) -> Option<Vec<(Id, u8)>> { let mut at = self.ver; let mut o = vec![]; for &(a, b, r, k) in self.log.iter().rev() { if at <= v { break; } if b != at { return None; } if r != NONE { o.push((r, k)); } at = a - 1; } if at > v { return None; } o.extend(self.settle()); o.sort_unstable_by_key(|x| (x.0, std::cmp::Reverse(x.1))); o.dedup_by_key(|x| x.0); Some(o) }
    /// С версии v менялись только наведение и нажатие
    pub fn only_state(&self, v: u64) -> bool { let mut at = self.ver; for &(a, b, _, k) in self.log.iter().rev() { if at <= v { break; } if b != at || k != STATE { return false; } at = a - 1; } at <= v }
    pub fn append(&mut self, p: Id, c: Id) { self.nodes[c as usize].parent = p; self.nodes[p as usize].children.push(c); self.touch(p, c); }
    pub fn insert_before(&mut self, p: Id, c: Id, before: Id) {
        self.nodes[c as usize].parent = p;
        let ch = &mut self.nodes[p as usize].children;
        let i = ch.iter().position(|&x| x == before).unwrap_or(ch.len());
        ch.insert(i, c); self.touch(p, c);
    }
    pub fn remove(&mut self, c: Id) {
        let p = self.nodes[c as usize].parent; if p == NONE { return; }
        self.touch(p, c); let ch = &mut self.nodes[p as usize].children;
        // Чаще всего удаляют с одного из концов
        if ch.last() == Some(&c) { ch.pop(); } else if let Some(i) = ch.iter().position(|&x| x == c) { ch.remove(i); }
        self.nodes[c as usize].parent = NONE;
    }
    pub fn set_text(&mut self, n: Id, s: String) { if let Data::Text(t) | Data::Comment(t) = &mut self.nodes[n as usize].data { let same = t.is_empty() == s.is_empty(); *t = s; let p = self.parent(n).unwrap_or(n); self.soak(p); match self.parent(n) { Some(p) if self.is_css(p) => { self.css += 1; self.ver += 1; } Some(p) if !same => self.changed(p, &[]), _ => self.hit(NONE) } } }
    /// Освобождает отсоединённое дерево целиком
    pub fn release(&mut self, r: Id) { if let Data::Free = self.nodes[r as usize].data { return; } let mut v = self.descendants(r); v.push(r); for n in v { self.xml.remove(&n); self.said.borrow_mut().remove(&n); if let Some(h) = self.hosts.remove(&n) { self.shadow.remove(&h); } if let Some((s, _)) = self.shadow.remove(&n) { self.hosts.remove(&s); self.release(s); } self.nodes[n as usize] = Node { parent: NONE, children: vec![], data: Data::Free }; self.free.push(n); } }
    /// Родитель в дереве отображения
    pub fn up(&self, n: Id) -> Option<Id> { let p = self.parent(n)?; if self.hosts.is_empty() { return Some(p); } if self.shadow.contains_key(&p) { return self.slot_of(n); } Some(self.hosts.get(&p).copied().unwrap_or(p)) }
    /// Дети в дереве отображения: у хозяина — теневое дерево, у <slot> — вставленные в него узлы
    pub fn kids(&self, n: Id) -> Cow<'_, [Id]> { if !self.hosts.is_empty() { if let Some(r) = self.shadow.get(&n) { return self.children(r.0).into(); } if self.tag(n) == "slot" { let v = self.assigned(n); if !v.is_empty() { return v.into(); } } } self.children(n).into() }
    fn slots(&self, root: Id) -> impl Iterator<Item = Id> + '_ { self.descendants(root).into_iter().filter(|&s| self.tag(s) == "slot") }
    /// <slot>, в который попадает ребёнок хозяина
    pub fn slot_of(&self, n: Id) -> Option<Id> { let r = self.shadow.get(&self.parent(n)?)?.0; if !matches!(self.node(n).data, Data::Element { .. } | Data::Text(_)) { return None; } let k = self.attr(n, "slot").unwrap_or(""); self.slots(r).find(|&s| self.attr(s, "name").unwrap_or("") == k) }
    pub fn assigned(&self, s: Id) -> Vec<Id> { let r = self.root_of(s); let Some(&h) = self.hosts.get(&r) else { return vec![] }; let k = self.attr(s, "name").unwrap_or(""); if self.slots(r).find(|&x| self.attr(x, "name").unwrap_or("") == k) != Some(s) { return vec![]; } self.children(h).iter().copied().filter(|&c| matches!(self.node(c).data, Data::Element { .. } | Data::Text(_)) && self.attr(c, "slot").unwrap_or("") == k).collect() }
    pub fn attach(&mut self, h: Id, closed: bool) -> Id { let r = self.create(Data::Fragment); self.shadow.insert(h, (r, closed)); self.hosts.insert(r, h); self.ver += 1; self.css += 1; *self.wet.get_mut() = None; r }
    /// Теневые деревья, записанные в разметке: <template shadowrootmode>
    pub fn declare(&mut self) { let l: Vec<Id> = self.descendants(0).into_iter().filter(|&n| self.tag(n) == "template" && self.attr(n, "shadowrootmode").is_some()).collect(); for t in l { let Some(h) = self.parent(t).filter(|p| self.is_element(*p) && !self.shadow.contains_key(p)) else { continue }; let r = self.attach(h, self.attr(t, "shadowrootmode") == Some("closed")); for c in self.children(t).to_vec() { self.remove(c); self.append(r, c); } self.remove(t); } }
    /// Корень с учётом теневых деревьев; 0 — узел показан в документе
    pub fn top(&self, n: Id) -> Id { let mut r = self.root_of(n); while let Some(&h) = self.hosts.get(&r) { r = self.root_of(h); } r }
    pub fn live(&self, n: Id) -> bool { self.top(n) == 0 }
    /// Узел и все его предки-элементы, начиная с самого узла
    pub fn line(&self, n: Option<Id>) -> Vec<Id> { let (mut v, mut x) = (vec![], n); while let Some(i) = x { if self.is_element(i) { v.push(i); } x = self.up(i); } v }
    pub fn is_xml(&self, n: Id) -> bool { !self.xml.is_empty() && self.xml.contains(&self.root_of(n)) }
    /// Пространство имён узла из XML: ближайший xmlns с тем же префиксом
    pub fn ns(&self, n: Id) -> Option<&str> { let k = match self.tag(n).split_once(':') { Some((p, _)) => format!("xmlns:{p}"), None => "xmlns".into() }; let mut x = Some(n); while let Some(i) = x { if let Some(v) = self.attr(i, &k) { return (!v.is_empty()).then_some(v); } x = self.parent(i); } None }
    pub fn root_of(&self, mut n: Id) -> Id { while let Some(p) = self.parent(n) { n = p; } n }
    /// Следующий узел в порядке обхода, не выходя за пределы root
    pub fn next(&self, n: Id, root: Id) -> Option<Id> { if let Some(&c) = self.children(n).first() { return Some(c); } self.skip(n, root) }
    pub fn skip(&self, mut n: Id, root: Id) -> Option<Id> { loop { if n == root { return None; } if let Some(s) = self.sibling(n, 1) { return Some(s); } n = self.parent(n)?; } }
    pub fn sibling(&self, n: Id, d: isize) -> Option<Id> { let c = self.children(self.parent(n)?); let i = if d < 0 && c.first() == Some(&n) { 0 } else { c.iter().position(|&x| x == n)? }; c.get(i.checked_add_signed(d)?).copied() }
    pub fn node(&self, i: Id) -> &Node { &self.nodes[i as usize] }
    pub fn children(&self, i: Id) -> &[Id] { &self.nodes[i as usize].children }
    pub fn parent(&self, i: Id) -> Option<Id> { let p = self.nodes[i as usize].parent; (p != NONE).then_some(p) }
    pub fn tag(&self, i: Id) -> &str { match &self.nodes[i as usize].data { Data::Element { tag, .. } => tag, _ => "" } }
    pub fn is_element(&self, i: Id) -> bool { matches!(self.nodes[i as usize].data, Data::Element { .. }) }
    /// Ползунок input type=range: наименьшее, наибольшее, шаг (0 — любой), текущее значение
    pub fn range(&self, n: Id) -> (f32, f32, f32, f32) {
        let g = |k: &str| self.attr(n, k).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()); let a = g("min").unwrap_or(0.0); let b = g("max").unwrap_or(100.0).max(a);
        let st = if self.attr(n, "step") == Some("any") { 0.0 } else { g("step").filter(|s| *s > 0.0).unwrap_or(1.0) }; (a, b, st, g("value").unwrap_or((a + b) / 2.0).clamp(a, b))
    }
    pub fn attr(&self, i: Id, n: &str) -> Option<&str> {
        match &self.nodes[i as usize].data { Data::Element { attrs, .. } => attrs.iter().find(|a| &*a.0 == n).map(|a| &*a.1), _ => None }
    }
    pub fn set_attr(&mut self, i: Id, n: &str, v: Option<&str>) {
        self.edits |= n == "contenteditable" && v.is_some();
        let mut old = vec![]; if let Data::Element { attrs, id, classes, .. } = &mut self.nodes[i as usize].data {
            if n == "class" { old = classes.clone(); } else if n == "id" { old.push(id.clone()); }
            match (attrs.iter().position(|a| &*a.0 == n), v) { (Some(k), Some(v)) => { if &*attrs[k].1 == v { return; } attrs[k].1 = v.into(); } (Some(k), None) => { attrs.remove(k); } (None, Some(v)) => attrs.push((n.into(), v.into())), (None, None) => return }
            match n { "id" => *id = v.unwrap_or("").into(), "class" => *classes = v.unwrap_or("").split_ascii_whitespace().map(Into::into).collect(), _ => {} }
            if self.is_css(i) { self.css += 1; } self.soak(i);
            // Что именно поменялось и есть ли это в правилах
            let mut m = vec![mark(3, n)]; let s = self.sens.borrow().clone();
            match n { "class" => { let Data::Element { classes, .. } = &self.nodes[i as usize].data else { return }; m.extend(old.iter().filter(|c| !classes.contains(c)).chain(classes.iter().filter(|c| !old.contains(c))).map(|c| mark(2, c))); } "id" => m.extend([mark(1, &old[0]), mark(1, v.unwrap_or(""))]), _ => {} }
            if !self.hosts.is_empty() && matches!(n, "slot" | "name") { self.ver += 1; *self.wet.get_mut() = None; return; }
            let quiet = n.starts_with("data-") || n.starts_with("aria-") || matches!(n, "class" | "id" | "title" | "alt" | "role" | "tabindex" | "href" | "src" | "srcset" | "sizes" | "d" | "value" | "transform" | "viewbox" | "points" | "content" | "jslog");
            if quiet && !m.iter().any(|x| s.seen.contains(x)) { self.hit(NONE); } else { let own = quiet || matches!(n, "style" | "hidden" | "width" | "height" | "fill" | "stroke" | "opacity" | "checked" | "selected" | "disabled"); self.alter(i, &m, &s, own); }
        }
    }
    /// Редактируемое поле (contenteditable), внутри которого лежит узел: самое внешнее
    pub fn host(&self, n: Id) -> Option<Id> {
        if !self.edits { return None; } let (mut x, mut o) = (Some(n), None);
        while let Some(i) = x { match self.attr(i, "contenteditable") { Some("false") => break, Some(_) => o = Some(i), None => {} } x = self.parent(i); } o
    }
    /// Нередактируемый островок внутри поля
    pub fn host_free(&self, n: Id) -> bool { self.edits && self.ancestor(n, |d, x| d.attr(x, "contenteditable").is_some()).is_some_and(|x| self.attr(x, "contenteditable") == Some("false")) }
    /// Лежит ли узел внутри p или совпадает с ним
    pub fn within(&self, n: Id, p: Id) -> bool { self.ancestor(n, |_, x| x == p).is_some() }
    pub fn text_of(&self, i: Id) -> String {
        let mut s = String::new();
        self.collect_text(i, &mut s);
        s
    }
    fn collect_text(&self, i: Id, s: &mut String) {
        if let Data::Text(t) = &self.node(i).data { s.push_str(t); }
        for &c in self.children(i) { self.collect_text(c, s); }
    }
    /// Обход всех потомков в порядке документа.
    pub fn descendants(&self, root: Id) -> Vec<Id> {
        let mut out = vec![];
        let mut st: Vec<Id> = self.children(root).iter().rev().copied().collect();
        while let Some(n) = st.pop() { out.push(n); st.extend(self.children(n).iter().rev()); }
        out
    }
    pub fn find_tag(&self, root: Id, tag: &str) -> Option<Id> { self.descendants(root).into_iter().find(|&n| self.tag(n) == tag) }
    pub fn ancestor(&self, mut n: Id, f: impl Fn(&Dom, Id) -> bool) -> Option<Id> {
        loop { if f(self, n) { return Some(n); } n = self.parent(n)?; }
    }
}
impl Default for Dom { fn default() -> Self { Self::new() } }
