//! DOM: плоская арена узлов.
use std::{borrow::Cow, collections::HashMap};
pub type Id = u32;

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
pub struct Dom { pub nodes: Vec<Node>, pub quirks: bool, /// растёт при любом изменении
    pub ver: u64, /// растёт, когда меняются <style> и <link>
    pub css: u64, pub free: Vec<Id>, /// цепочки предков: под курсором, под нажатой кнопкой, в фокусе
    pub chain: [Vec<Id>; 3], /// теневые деревья: хозяин → корень (true — закрытое) и обратно
    pub shadow: HashMap<Id, (Id, bool)>, pub hosts: HashMap<Id, Id> }

pub const NONE: Id = u32::MAX;

impl Dom {
    pub fn new() -> Dom { Dom { nodes: vec![Node { parent: NONE, children: vec![], data: Data::Document }], quirks: false, ver: 1, css: 1, free: vec![], chain: Default::default(), shadow: Default::default(), hosts: Default::default() } }
    pub fn create(&mut self, data: Data) -> Id { let n = Node { parent: NONE, children: vec![], data }; if let Some(i) = self.free.pop() { self.nodes[i as usize] = n; return i; } self.nodes.push(n); (self.nodes.len() - 1) as Id }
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
    fn touch(&mut self, p: Id, c: Id) { self.ver += 1; if self.is_css(p) || self.has_css(c) { self.css += 1; } }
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
    pub fn set_text(&mut self, n: Id, s: String) { if let Data::Text(t) | Data::Comment(t) = &mut self.nodes[n as usize].data { *t = s; self.ver += 1; if let Some(p) = self.parent(n) { if self.is_css(p) { self.css += 1; } } } }
    /// Освобождает отсоединённое дерево целиком
    pub fn release(&mut self, r: Id) { if let Data::Free = self.nodes[r as usize].data { return; } let mut v = self.descendants(r); v.push(r); for n in v { if let Some(h) = self.hosts.remove(&n) { self.shadow.remove(&h); } if let Some((s, _)) = self.shadow.remove(&n) { self.hosts.remove(&s); self.release(s); } self.nodes[n as usize] = Node { parent: NONE, children: vec![], data: Data::Free }; self.free.push(n); } }
    /// Родитель в дереве отображения
    pub fn up(&self, n: Id) -> Option<Id> { let p = self.parent(n)?; if self.hosts.is_empty() { return Some(p); } if self.shadow.contains_key(&p) { return self.slot_of(n); } Some(self.hosts.get(&p).copied().unwrap_or(p)) }
    /// Дети в дереве отображения: у хозяина — теневое дерево, у <slot> — вставленные в него узлы
    pub fn kids(&self, n: Id) -> Cow<'_, [Id]> { if !self.hosts.is_empty() { if let Some(r) = self.shadow.get(&n) { return self.children(r.0).into(); } if self.tag(n) == "slot" { let v = self.assigned(n); if !v.is_empty() { return v.into(); } } } self.children(n).into() }
    fn slots(&self, root: Id) -> impl Iterator<Item = Id> + '_ { self.descendants(root).into_iter().filter(|&s| self.tag(s) == "slot") }
    /// <slot>, в который попадает ребёнок хозяина
    pub fn slot_of(&self, n: Id) -> Option<Id> { let r = self.shadow.get(&self.parent(n)?)?.0; if !matches!(self.node(n).data, Data::Element { .. } | Data::Text(_)) { return None; } let k = self.attr(n, "slot").unwrap_or(""); self.slots(r).find(|&s| self.attr(s, "name").unwrap_or("") == k) }
    pub fn assigned(&self, s: Id) -> Vec<Id> { let r = self.root_of(s); let Some(&h) = self.hosts.get(&r) else { return vec![] }; let k = self.attr(s, "name").unwrap_or(""); if self.slots(r).find(|&x| self.attr(x, "name").unwrap_or("") == k) != Some(s) { return vec![]; } self.children(h).iter().copied().filter(|&c| matches!(self.node(c).data, Data::Element { .. } | Data::Text(_)) && self.attr(c, "slot").unwrap_or("") == k).collect() }
    pub fn attach(&mut self, h: Id, closed: bool) -> Id { let r = self.create(Data::Fragment); self.shadow.insert(h, (r, closed)); self.hosts.insert(r, h); self.ver += 1; self.css += 1; r }
    /// Теневые деревья, записанные в разметке: <template shadowrootmode>
    pub fn declare(&mut self) { let l: Vec<Id> = self.descendants(0).into_iter().filter(|&n| self.tag(n) == "template" && self.attr(n, "shadowrootmode").is_some()).collect(); for t in l { let Some(h) = self.parent(t).filter(|p| self.is_element(*p) && !self.shadow.contains_key(p)) else { continue }; let r = self.attach(h, self.attr(t, "shadowrootmode") == Some("closed")); for c in self.children(t).to_vec() { self.remove(c); self.append(r, c); } self.remove(t); } }
    /// Корень с учётом теневых деревьев; 0 — узел показан в документе
    pub fn top(&self, n: Id) -> Id { let mut r = self.root_of(n); while let Some(&h) = self.hosts.get(&r) { r = self.root_of(h); } r }
    pub fn live(&self, n: Id) -> bool { self.top(n) == 0 }
    /// Узел и все его предки-элементы, начиная с самого узла
    pub fn line(&self, n: Option<Id>) -> Vec<Id> { let (mut v, mut x) = (vec![], n); while let Some(i) = x { if self.is_element(i) { v.push(i); } x = self.up(i); } v }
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
    pub fn attr(&self, i: Id, n: &str) -> Option<&str> {
        match &self.nodes[i as usize].data { Data::Element { attrs, .. } => attrs.iter().find(|a| &*a.0 == n).map(|a| &*a.1), _ => None }
    }
    pub fn set_attr(&mut self, i: Id, n: &str, v: Option<&str>) {
        if let Data::Element { attrs, id, classes, .. } = &mut self.nodes[i as usize].data {
            match (attrs.iter().position(|a| &*a.0 == n), v) { (Some(k), Some(v)) => { if &*attrs[k].1 == v { return; } attrs[k].1 = v.into(); } (Some(k), None) => { attrs.remove(k); } (None, Some(v)) => attrs.push((n.into(), v.into())), (None, None) => return }
            match n { "id" => *id = v.unwrap_or("").into(), "class" => *classes = v.unwrap_or("").split_ascii_whitespace().map(Into::into).collect(), _ => {} }
            self.ver += 1; if self.is_css(i) { self.css += 1; }
        }
    }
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
