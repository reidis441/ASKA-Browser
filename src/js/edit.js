// Правка текста прямо на странице (contenteditable). Загружается при первом вводе в такое поле.
(function ($) {
'use strict';
const { fire, dispatch, T, sel, cmp, ranges } = $.kit, G = globalThis;
const isText = n => n.nodeType === 3, block = n => n.nodeType === 1 && !/^(inline|contents|none)/.test($.cs(n, 'display', 0)), solid = n => n.nodeType === 1 && (n.getAttribute('contenteditable') === 'false' || /^(img|svg|video|canvas|input|button|textarea|select|iframe|object|hr)$/.test(n.localName));
const idx = n => [...n.parentNode.childNodes].indexOf(n);
/** Поле как одна строка: t — текст, где блоки разделены переводом строки, s — откуда взялся каждый кусок */
const flat = h => { let t = '', gap = false; const s = [], brk = () => { if (gap) { t += '\n'; gap = false; } };
  const walk = e => { let any = false; const kids = [...e.childNodes];
    kids.forEach((c, i) => {
      if (isText(c)) { if (!c.data || /\n/.test(c.data) && !c.data.trim() && !/^pre|break/.test($.cs(e, 'white-space', 0))) return; brk(); s.push({ n: c, at: t.length, len: c.data.length }); t += c.data; any = true; }
      else if (c.nodeType !== 1) return;
      else if (c.localName === 'br') { brk(); const last = !kids.slice(i + 1).some(x => x.nodeType === 1 || isText(x) && x.data); s.push({ n: c, at: t.length, len: last ? 0 : 1 }); if (!last) t += '\n'; any = true; }
      else if (solid(c)) { brk(); s.push({ n: c, at: t.length, len: 1 }); t += '\ufffc'; any = true; }
      else if (block(c)) { if (t || s.length) gap = true; if (!walk(c)) { brk(); s.push({ n: c, at: t.length, len: 0, in: true }); } gap = true; any = true; }
      else any = walk(c) || any;
    }); return any; };
  walk(h); return { t, s }; };
/** Номер в этой строке → место в документе; end — предпочесть конец предыдущего куска */
const spot = (h, f, i, end) => { let q = null; for (const x of f.s) { if (x.at > i) break; if (x.at + x.len >= i) { if (!q || !end || x.at === i && x.len === 0) q = x; if (end && isText(x.n) && x.at + x.len === i && x.len) return [x.n, x.len]; if (isText(x.n) && x.at + x.len > i) q = x; } }
  if (!q) { const l = f.s.at(-1); if (!l) return [h, 0]; q = l; i = l.at + l.len; }
  return isText(q.n) ? [q.n, i - q.at] : q.in ? [q.n, 0] : [q.n.parentNode, idx(q.n) + (i > q.at ? 1 : 0)]; };
const place = (f, n, o) => { let r = 0; for (const x of f.s) { if (x.n === n) return x.at + (x.in ? 0 : Math.min(o, x.len)); const c = cmp(n, o, x.n.parentNode, idx(x.n)); if (c <= 0) return n.nodeType === 1 || x.at <= r ? x.at : r; r = x.at + x.len; } return r; };
const blockOf = (n, h) => { while (n && n !== h && !block(n)) n = n.parentNode; return n ?? h; };
const pre = n => /^pre|break/.test($.cs(isText(n) ? n.parentNode : n, 'white-space', 0));
const plain = h => h.getAttribute('contenteditable') === 'plaintext-only';
/** Пустая строка держится на <br> */
const prop = b => { if (b.nodeType === 1 && b.localName !== 'br' && ![...b.childNodes].some(c => isText(c) ? c.data : c.nodeType === 1 && (c.localName === 'br' || solid(c) || c.childNodes.length && !prop(c)))) { for (const c of [...b.childNodes]) if (isText(c)) c.remove(); if (!b.childNodes.length) b.appendChild(document.createElement('br')); return true; } return false; };
const bounds = () => { const r = sel.getRangeAt(0); return [r.startContainer, r.startOffset, r.endContainer, r.endOffset]; };
/** Удалить от одного места до другого; строки по краям сливаются */
const cut = (h, a, ao, b, bo) => { const p = blockOf(a, h), q = blockOf(b, h), r = document.createRange(); r.setStart(a, ao); r.setEnd(b, bo);
  const at = isText(a) ? null : a.childNodes[ao - 1] ?? null; r.deleteContents(); let sp = [a, ao];
  if (!a.isConnected) sp = [r.startContainer, r.startOffset]; else if (!isText(a)) sp = [a, at && at.parentNode === a ? idx(at) + 1 : 0];
  if (p !== q && q !== h && q.isConnected && !q.contains(p)) { if (p.lastChild?.localName === 'br' && p !== h) { if (sp[0] === p) sp[1] = Math.min(sp[1], p.childNodes.length - 1); p.lastChild.remove(); } let up = q.parentNode; const kids = [...q.childNodes]; if (p === h) for (const c of kids) h.insertBefore(c, q); else for (const c of kids) p.appendChild(c); q.remove(); while (up && up !== h && !up.firstChild) { const x = up.parentNode; up.remove(); up = x; } }
  const [n] = sp; if (isText(n) && !n.data) { const u = n.parentNode; sp = [u, idx(n)]; n.remove(); }
  const e = blockOf(sp[0], h); if (prop(e)) sp = [e, 0]; sel.collapse(sp[0], sp[1]); };
/** Вставить текст в курсор */
const put = (h, s) => { let [n, o] = bounds(); if (!isText(n)) { const l = n.childNodes[o - 1], r = n.childNodes[o]; if (l && isText(l)) { n = l; o = l.data.length; } else if (r && isText(r)) { n = r; o = 0; } }
  if (!pre(n) && !plain(h)) { const d = isText(n) ? n.data : ''; if (s[0] === ' ' && (!o || /[ \n]/.test(d[o - 1]) || o === d.length && s.length === 1)) s = '\xa0' + s.slice(1); else if (o > 1 && d[o - 1] === '\xa0' && /[^\s]/.test(d[o - 2]) && !/^\s/.test(s)) { n.replaceData(o - 1, 1, ' '); } }
  if (isText(n)) { n.insertData(o, s); sel.collapse(n, o + s.length); return; }
  const br = n.childNodes[o], t = document.createTextNode(s); n.insertBefore(t, br ?? null); if (br?.localName === 'br' && !br.nextSibling) br.remove(); sel.collapse(t, s.length); };
const line = h => { let [n, o] = bounds(); if (plain(h) || pre(n) && blockOf(n, h) === h && isText(n)) { const d = isText(n) ? n.data : ''; put(h, o === d.length && !(isText(n) && n.nextSibling) && d.at(-1) !== '\n' ? '\n\n' : '\n'); const [m, k] = bounds(); if (isText(m) && m.data.slice(k - 2, k) === '\n\n' && k === m.data.length && !/\n$/.test(d)) sel.collapse(m, k - 1); return; }
  const br = document.createElement('br'); if (isText(n)) { const p = n.parentNode, r = o >= n.data.length ? n.nextSibling : o ? n.splitText(o) : n; p.insertBefore(br, r); } else n.insertBefore(br, n.childNodes[o] ?? null);
  let x = br.nextSibling; while (x && isText(x) && !x.data) x = x.nextSibling; if (!x) br.after(document.createElement('br')); sel.collapse(br.parentNode, idx(br) + 1); };
const para = h => { if (plain(h)) return line(h); let [n, o] = bounds(), b = blockOf(n, h);
  if (b === h) { const d = document.createElement('div'); let c = isText(n) || n !== h ? n : h.childNodes[o]; if (isText(n) && n.parentNode === h) c = o ? n.splitText(o) : n; else if (n !== h) { while (c.parentNode !== h) c = c.parentNode; const r = document.createRange(); r.setStart(n, o); r.setEndAfter(c); c = r.extractContents().firstChild; if (c) h.insertBefore(c, [...h.childNodes].find(x => x.contains(n))?.nextSibling ?? null); }
    const at = c ?? null; h.insertBefore(d, at); while (d.nextSibling && !block(d.nextSibling)) d.appendChild(d.nextSibling); if (!d.previousSibling) h.insertBefore(document.createElement('div'), d).appendChild(document.createElement('br')); prop(d); sel.collapse(d, 0); return; }
  const r = document.createRange(); r.setStart(n, o); r.setEnd(b, b.childNodes.length); const f = r.extractContents(), c = b.cloneNode(false); c.removeAttribute('id'); c.append(f); b.after(c); prop(b); prop(c); let x = c; while (x.firstChild && x.firstChild.nodeType === 1 && x.firstChild.localName !== 'br' && !solid(x.firstChild)) x = x.firstChild; isText(x.firstChild ?? x) ? sel.collapse(x.firstChild, 0) : sel.collapse(x, 0); };
const WORD = /[\p{L}\p{N}_]/u;
/** На сколько сдвинуться: по букве или по слову */
const hop = (t, i, d, word) => { if (d < 0) { if (i <= 0) return 0; if (!word) { const m = /(?:\p{RI}\p{RI}|(?:[^\p{M}\u200d\ufe0f]\p{M}*\ufe0f?\p{EMod}?\u200d)*[^\p{M}\u200d\ufe0f][\p{M}\ufe0f]*\p{EMod}?)$/u.exec(t.slice(Math.max(0, i - 40), i)); return i - (m?.[0].length || 1); } while (i && !WORD.test(t[i - 1]) && t[i - 1] !== '\n') i--; if (i && t[i - 1] === '\n') return i - 1; while (i && WORD.test(t[i - 1])) i--; return i; }
  if (i >= t.length) return t.length; if (!word) { const m = /^(?:\p{RI}\p{RI}|[^][\p{M}\ufe0f]*\p{EMod}?(?:\u200d[^][\p{M}\ufe0f]*\p{EMod}?)*)/u.exec(t.slice(i, i + 40)); return i + (m?.[0].length || 1); } if (t[i] === '\n') return i + 1; while (i < t.length && WORD.test(t[i])) i++; while (i < t.length && !WORD.test(t[i]) && t[i] !== '\n') i++; return i; };
let goal = null;
const go = (h, n, o, ext) => { if (ext) sel.extend(n, o); else sel.collapse(n, o); };
const move = (h, op, m) => { const ext = !!(m & 2), ctrl = !!(m & 1), n = sel.focusNode, o = sel.focusOffset;
  if (op === 'left' || op === 'right') { const d = op === 'left' ? -1 : 1; if (!ext && !ctrl && !sel.isCollapsed) { const b = bounds(); return go(h, ...(d < 0 ? b.slice(0, 2) : b.slice(2)), false); } const f = flat(h), i = hop(f.t, place(f, n, o), d, ctrl); return go(h, ...spot(h, f, i, d > 0), ext); }
  const c = $.caretBox(n, o); if (!c) return; const b = $.rect(h);
  if (op === 'home' || op === 'end') { if (ctrl) { const f = flat(h); return go(h, ...spot(h, f, op === 'home' ? 0 : f.t.length, op === 'end'), ext); } const p = $.caretAt(op === 'home' ? b[0] - 1e4 : b[0] + b[2] + 1e4, c[1] + c[3] / 2, h); if (p) go(h, ...p, ext); return; }
  const x = goal ?? c[0], up = op === 'up'; let p = null; for (let k = 1; k <= 6 && !p; k++) { const y = up ? c[1] - c[3] * (k - .5) : c[1] + c[3] * (k + .5), q = $.caretAt(x, y, h); if (!q) break; const r = $.caretBox(...q); if (r && (up ? r[1] < c[1] - 1 : r[1] > c[1] + 1)) p = q; } if (p) { go(h, ...p, ext); goal = x; } else { const f = flat(h); go(h, ...spot(h, f, up ? 0 : f.t.length, !up), ext); } };
const text = h => { if (sel.isCollapsed) return ''; const f = flat(h), b = bounds(); return f.t.slice(place(f, b[0], b[1]), place(f, b[2], b[3])).replaceAll('\ufffc', '').replaceAll('\xa0', ' '); };
/** Показать курсор, если он за краем */
const show = h => { const n = sel.focusNode; if (!n) return; for (let e = isText(n) ? n.parentNode : n; e; e = e.parentElement) { const s = $.sc(e); if (!s) continue; const c = $.caretBox(n, sel.focusOffset), r = $.rect(e); if (!c || !r) return; if (c[1] + c[3] > r[1] + r[3] - 2) e.scrollTop += c[1] + c[3] - r[1] - r[3] + 6; else if (c[1] < r[1]) e.scrollTop -= r[1] - c[1] + 6; if (c[0] > r[0] + r[2] - 2) e.scrollLeft += c[0] - r[0] - r[2] + 12; else if (c[0] < r[0]) e.scrollLeft -= r[0] - c[0] + 12; }
  const c = $.caretBox(n, sel.focusOffset); if (c && (c[1] < 0 || c[1] + c[3] > innerHeight) && $.cs(h, 'position', 0) !== 'fixed') scrollBy(0, c[1] < 0 ? c[1] - 20 : c[1] + c[3] - innerHeight + 20); };
/** Правка с событиями: сайт может отменить её и сделать по-своему */
const act = (h, type, data, dt, r, f) => { const o = { bubbles: true, composed: true, inputType: type, data, dataTransfer: dt }, e = new InputEvent('beforeinput', { ...o, cancelable: true }, T); ranges.set(e, r ? [r] : []);
  if (!dispatch(h, e)) return false; if (!h.isConnected) return false; f(); fire(h, 'input', o, InputEvent); return true; };
const own = h => { const f = sel.focusNode; if (!f || !h.contains(f) || !h.contains(sel.anchorNode)) { const f = flat(h); sel.collapse(...spot(h, f, f.t.length, true)); } };
const del = h => { if (!sel.isCollapsed) cut(h, ...bounds()); };
$.edit = (op, data, m) => { const h = $.host($.focused()); if (!h) return null; own(h); if (op !== 'up' && op !== 'down') goal = null; let out = null; const cur = () => sel.getRangeAt(0).cloneRange();
  const clip = (type, s, html) => { const d = new DataTransfer(); if (s !== null) { d.setData('text/plain', s); if (html) d.setData('text/html', html); } const t = isText(sel.focusNode) ? sel.focusNode.parentNode : sel.focusNode; return [fire(t, type, { bubbles: true, cancelable: true, composed: true, clipboardData: d }, ClipboardEvent), d]; };
  switch (op) {
    case 'insert': act(h, 'insertText', data, null, cur(), () => { del(h); put(h, data); }); break;
    case 'paste': { const [ok, d] = clip('paste', data); if (!ok) break; act(h, 'insertFromPaste', plain(h) ? data : null, d, cur(), () => { del(h); data.split('\n').forEach((l, i) => { if (i) para(h); if (l) put(h, l); }); }); break; }
    case 'copy': case 'cut': { const b = !sel.isCollapsed, s = text(h); const x = document.createElement('div'); if (b) x.append(sel.getRangeAt(0).cloneContents()); const [ok, d] = clip(op, null); if (!ok) { out = d.getData('text/plain') || null; break; } if (!b) break; out = s; if (op === 'cut') act(h, 'deleteByCut', null, null, cur(), () => del(h)); break; }
    case 'back': case 'delete': { const d = op === 'back' ? -1 : 1, w = !!(m & 1); let r = cur(); if (r.collapsed) { const f = flat(h), i = place(f, r.startContainer, r.startOffset), j = hop(f.t, i, d, w); if (i !== j) { const a = spot(h, f, Math.min(i, j), f.t[Math.min(i, j)] === '\n'), b = spot(h, f, Math.max(i, j), f.t[Math.max(i, j) - 1] !== '\n'); r = document.createRange(); r.setStart(...a); r.setEnd(...b); } }
      act(h, 'delete' + (sel.isCollapsed && w ? 'Word' : 'Content') + (d < 0 ? 'Backward' : 'Forward'), null, null, r, () => { if (!r.collapsed) cut(h, r.startContainer, r.startOffset, r.endContainer, r.endOffset); }); break; }
    case 'enter': m & 2 ? act(h, 'insertLineBreak', null, null, cur(), () => { del(h); line(h); }) : act(h, 'insertParagraph', null, null, cur(), () => { del(h); para(h); }); break;
    case 'all': sel.selectAllChildren(h); return null;
    case 'word': { const f = flat(h); let i = place(f, sel.focusNode, sel.focusOffset), j = i; while (i && WORD.test(f.t[i - 1])) i--; while (j < f.t.length && WORD.test(f.t[j])) j++; if (j > i) { sel.collapse(...spot(h, f, i, false)); sel.extend(...spot(h, f, j, true)); } return null; }
    default: move(h, op, m);
  }
  const f = $.focused(); if (f && $.host(f) === h) show(h); return out; };
$.hop = (h, d, word, ext) => { const f = flat(h), i = hop(f.t, place(f, sel.focusNode, sel.focusOffset), d, word); go(h, ...spot(h, f, i, d > 0), ext); };
})
