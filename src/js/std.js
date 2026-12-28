// Редко используемые части стандартной библиотеки. Выполняется один раз при создании страницы;
// функции компилируются только при первом вызове.
(function ($) {
'use strict';
// Имя класса платформы в Object.prototype.toString: по нему библиотеки отличают такие объекты от обычных
const tagAs = (p, k) => { if (p && typeof p === 'object' && !Object.hasOwn(p, Symbol.toStringTag) && !(p instanceof Error) && !/^(Object|Function|Array|Date|RegExp|Boolean|Number|String|Error|Proxy)$/.test(k)) Object.defineProperty(p, Symbol.toStringTag, { value: k, configurable: true }); };
const def = (o, m) => { for (const k of Reflect.ownKeys(m)) { const d = Object.getOwnPropertyDescriptor(m, k); d.enumerable = false; Object.defineProperty(o, k, d); if (o === globalThis && typeof d.value === 'function' && /^[A-Z]/.test(k)) tagAs(d.value.prototype, k); } return o; };
$.def = def; $.q = Symbol(); $.re = Symbol(); $.kind = Symbol();
const { iterator, asyncIterator, toStringTag } = Symbol, has = Object.prototype.hasOwnProperty, G = globalThis;
const int = x => { x = Math.trunc(+x); return x !== x ? 0 : x; }, rel = (x, l) => { x = int(x); return x < 0 ? Math.max(l + x, 0) : Math.min(x, l); };
const fn = f => { if (typeof f !== 'function') throw new TypeError(typeof f + ' is not a function'); return f; };

def(Array, {
  from(src, map, self) {
    if (map !== undefined) fn(map); if (src == null) throw new TypeError(src + ' is not iterable');
    const C = typeof this === 'function' && this !== Array ? this : null; let i = 0;
    if (src[iterator] != null) { const o = C ? new C() : []; for (const v of src) { const x = map ? map.call(self, v, i) : v; if (C) o[i] = x; else o.push(x); i++; } if (C) o.length = i; return o; }
    const n = Math.max(int(src.length), 0), o = C ? new C(n) : new Array(n); for (; i < n; i++) o[i] = map ? map.call(self, src[i], i) : src[i]; if (C) o.length = n; return o;
  },
  async fromAsync(src, map) { const o = []; let i = 0; if (src[asyncIterator] || src[iterator]) for await (const v of src) o.push(map ? await map(v, i++) : v); else for (; i < src.length; i++) { const v = await src[i]; o.push(map ? await map(v, i) : v); } return o; },
});
const AP = Array.prototype;
def(AP, {
  toSorted(c) { return AP.slice.call(this).sort(c); }, toReversed() { return AP.slice.call(this).reverse(); }, toSpliced(...a) { const r = AP.slice.call(this); r.splice(...a); return r; },
  with(i, v) { const r = AP.slice.call(this); i = int(i); if (i < 0) i += r.length; if (i < 0 || i >= r.length) throw new RangeError('Invalid index : ' + i); r[i] = v; return r; },
  copyWithin(t, s, e) { const n = this.length; t = rel(t, n); s = rel(s, n); e = e === undefined ? n : rel(e, n); const c = AP.slice.call(this, s, e); for (let i = 0; i < c.length && t + i < n; i++) this[t + i] = c[i]; return this; },
  toLocaleString() { return AP.map.call(this, x => x == null ? '' : x.toLocaleString()).join(','); },
});
Object.defineProperty(AP, Symbol.unscopables, { value: { __proto__: null, at: true, copyWithin: true, entries: true, fill: true, find: true, findIndex: true, findLast: true, findLastIndex: true, flat: true, flatMap: true, includes: true, keys: true, toReversed: true, toSorted: true, toSpliced: true, values: true }, configurable: true });
const TA = G['%TypedArray'], TP = TA.prototype; delete G['%TypedArray'];
def(TA, { from(s, m, t) { return new this(Array.from(s, m, t)); }, of(...a) { return new this(a); } });
def(TP, { copyWithin: AP.copyWithin, toSorted(c) { return this.slice().sort(c); }, toReversed() { return this.slice().reverse(); }, with(i, v) { const r = this.slice(); r[i < 0 ? r.length + i : i] = v; return r; }, toLocaleString: AP.toLocaleString });
def(ArrayBuffer.prototype, { resize() { throw new TypeError('ArrayBuffer is not resizable'); }, transfer(n = this.byteLength) { const b = new ArrayBuffer(n); new Uint8Array(b).set(new Uint8Array(this, 0, Math.min(n, this.byteLength))); return b; }, get resizable() { return false; }, get maxByteLength() { return this.byteLength; }, get detached() { return false; } });

const group = (it, f, add) => { let i = 0; for (const v of it) add(f(v, i++), v); };
def(Object, { groupBy(it, f) { const o = Object.create(null); group(it, f, (k, v) => { typeof k === 'symbol' || (k = '' + k); (o[k] ??= []).push(v); }); return o; } });
def(Map, { groupBy(it, f) { const m = new Map(); group(it, f, (k, v) => { const a = m.get(k); a ? a.push(v) : m.set(k, [v]); }); return m; } });
def(Map.prototype, { getOrInsert(k, v) { if (!this.has(k)) this.set(k, v); return this.get(k); }, getOrInsertComputed(k, f) { if (!this.has(k)) this.set(k, f(k)); return this.get(k); } });
def(Object.prototype, {
  __defineGetter__(k, get) { Object.defineProperty(this, k, { get, enumerable: true, configurable: true }); }, __defineSetter__(k, set) { Object.defineProperty(this, k, { set, enumerable: true, configurable: true }); },
  __lookupGetter__(k) { for (let o = this; o; o = Object.getPrototypeOf(o)) { const d = Object.getOwnPropertyDescriptor(o, k); if (d) return d.get; } }, __lookupSetter__(k) { for (let o = this; o; o = Object.getPrototypeOf(o)) { const d = Object.getOwnPropertyDescriptor(o, k); if (d) return d.set; } },
});
const keysOf = s => ({ [iterator]: () => s.keys() });
def(Set.prototype, {
  union(o) { const r = new Set(this); for (const x of keysOf(o)) r.add(x); return r; }, intersection(o) { const r = new Set(); for (const x of this) if (o.has(x)) r.add(x); return r; }, difference(o) { const r = new Set(); for (const x of this) if (!o.has(x)) r.add(x); return r; },
  symmetricDifference(o) { const r = new Set(this); for (const x of keysOf(o)) this.has(x) ? r.delete(x) : r.add(x); return r; }, isSubsetOf(o) { for (const x of this) if (!o.has(x)) return false; return true; }, isSupersetOf(o) { for (const x of keysOf(o)) if (!this.has(x)) return false; return true; }, isDisjointFrom(o) { for (const x of this) if (o.has(x)) return false; return true; },
});
def(String, { raw(s, ...v) { const r = s.raw, n = r.length; let o = ''; for (let i = 0; i < n; i++) o += r[i] + (i + 1 < n && i < v.length ? v[i] : ''); return o; } });
for (const [m, t, a] of [['anchor', 'a', 'name'], ['big', 'big'], ['bold', 'b'], ['fixed', 'tt'], ['italics', 'i'], ['link', 'a', 'href'], ['small', 'small'], ['strike', 'strike'], ['sub', 'sub'], ['sup', 'sup']]) def(String.prototype, { [m](v) { return `<${t}${a ? ` ${a}="${String(v).replaceAll('"', '&quot;')}"` : ''}>${this}</${t}>`; } });
def(RegExp, { escape(s) { return String(s).replace(/[\\^$.*+?()[\]{}|\/]/g, '\\$&').replace(/^[0-9a-zA-Z]/, c => '\\x' + c.charCodeAt(0).toString(16)); } });
def(Math, { sumPrecise(it) { let s = 0, c = 0; for (const x of it) { const y = s + x; c += Math.abs(s) >= Math.abs(x) ? s - y + x : x - y + s; s = y; } return s + c; } });
def(Error, { isError(e) { return Object.prototype.toString.call(e) === '[object Error]' || e instanceof Error; } });

// Обещания
const PP = Promise.prototype;
def(PP, { catch(f) { return this.then(undefined, f); }, finally(f) { if (typeof f !== 'function') return this.then(f, f); const C = this.constructor; return this.then(v => C.resolve(f()).then(() => v), e => C.resolve(f()).then(() => { throw e; })); } });
const all = (C, it, each) => new C((ok, bad) => { const r = []; let n = 1, i = 0; const done = () => { if (!--n) ok(r); }; for (const p of it) { const k = i++; n++; let once = false; const put = v => { if (once) return; once = true; r[k] = v; done(); }; each(C.resolve(p), put, bad); } done(); });
def(Promise, {
  all(it) { return all(this, it, (p, put, bad) => p.then(put, bad)); }, allSettled(it) { return all(this, it, (p, put) => p.then(value => put({ status: 'fulfilled', value }), reason => put({ status: 'rejected', reason }))); },
  race(it) { return new this((ok, bad) => { for (const p of it) this.resolve(p).then(ok, bad); }); }, any(it) { return new this((ok, bad) => { all(Promise, it, (p, put) => this.resolve(p).then(ok, put)).then(e => bad(new AggregateError(e, 'All promises were rejected'))); }); },
  withResolvers() { let resolve, reject; const promise = new this((a, b) => { resolve = a; reject = b; }); return { promise, resolve, reject }; }, try(f, ...a) { return new this(r => r(f(...a))); },
});

// Методы итераторов
const IP = Object.getPrototypeOf(Object.getPrototypeOf([][iterator]()));
const Iterator = function Iterator() { if (new.target === undefined || new.target === Iterator) throw new TypeError('Abstract class Iterator not directly constructable'); };
Object.defineProperty(Iterator, 'prototype', { value: IP, writable: false }); def(IP, { constructor: Iterator, [toStringTag]: 'Iterator' }); def(G, { Iterator });
const wrap = it => ({ [iterator]: () => it });
def(IP, {
  *map(f) { let i = 0; for (const v of wrap(this)) yield f(v, i++); }, *filter(f) { let i = 0; for (const v of wrap(this)) if (f(v, i++)) yield v; }, *take(n) { if (n > 0) for (const v of wrap(this)) { yield v; if (--n <= 0) break; } }, *drop(n) { for (const v of wrap(this)) if (n > 0) n--; else yield v; }, *flatMap(f) { let i = 0; for (const v of wrap(this)) yield* f(v, i++); },
  reduce(f, ...a) { let i = 0, h = a.length > 0, s = a[0]; for (const v of wrap(this)) { if (h) s = f(s, v, i); else { s = v; h = true; } i++; } if (!h) throw new TypeError('Reduce of empty iterator with no initial value'); return s; }, toArray() { return [...wrap(this)]; }, forEach(f) { let i = 0; for (const v of wrap(this)) f(v, i++); }, some(f) { let i = 0; for (const v of wrap(this)) if (f(v, i++)) return true; return false; }, every(f) { let i = 0; for (const v of wrap(this)) if (!f(v, i++)) return false; return true; }, find(f) { let i = 0; for (const v of wrap(this)) if (f(v, i++)) return v; },
});
def(Iterator, { from(o) { const it = o[iterator] ? o[iterator]() : o; return it instanceof Iterator ? it : (function* () { yield* wrap(it); })(); } });
def(G, { FinalizationRegistry: class FinalizationRegistry { register() {} unregister() { return false; } } });

// Строковые представления чисел и дат
const RU = { m: ['января', 'февраля', 'марта', 'апреля', 'мая', 'июня', 'июля', 'августа', 'сентября', 'октября', 'ноября', 'декабря'], M: ['январь', 'февраль', 'март', 'апрель', 'май', 'июнь', 'июль', 'август', 'сентябрь', 'октябрь', 'ноябрь', 'декабрь'], s: ['янв.', 'февр.', 'мар.', 'апр.', 'мая', 'июн.', 'июл.', 'авг.', 'сент.', 'окт.', 'нояб.', 'дек.'], d: ['воскресенье', 'понедельник', 'вторник', 'среда', 'четверг', 'пятница', 'суббота'], w: ['вс', 'пн', 'вт', 'ср', 'чт', 'пт', 'сб'] };
const EN = { m: ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'], d: ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'] }; EN.M = EN.m; EN.s = EN.m.map(x => x.slice(0, 3)); EN.w = EN.d.map(x => x.slice(0, 3));
const loc = l => { l = Array.isArray(l) ? l[0] : l; return l ? String(l) : 'ru-RU'; }, ru = l => /^(ru|uk|be|kk)/i.test(l);
const CUR = { USD: '$', EUR: '€', RUB: '₽', GBP: '£', JPY: '¥', UAH: '₴', KZT: '₸', BYN: 'Br' };
class NumberFormat {
  #l; #o; constructor(l, o = {}) { this.#l = loc(l); this.#o = { ...o }; }
  format(x) {
    const o = this.#o, r = ru(this.#l); if (typeof x !== 'bigint') x = +x; let suf = '', pre = ''; if (x !== x) return r ? 'не число' : 'NaN'; if (o.style === 'percent') x *= 100;
    if (o.notation === 'compact' && typeof x === 'number') { for (const [v, a, b] of [[1e12, 'T', 'трлн'], [1e9, 'B', 'млрд'], [1e6, 'M', 'млн'], [1e3, 'K', 'тыс.']]) if (Math.abs(x) >= v) { x /= v; suf = r ? '\u00a0' + b : a; break; } }
    const cur = o.style === 'currency', mn = o.minimumFractionDigits ?? (cur ? 2 : 0), mx = Math.max(mn, o.maximumFractionDigits ?? (cur ? 2 : o.style === 'percent' ? 0 : o.notation === 'compact' ? (Math.abs(x) < 100 ? 1 : 0) : 3)); const neg = x < 0; if (neg) x = -x;
    let s; if (typeof x === 'bigint') s = String(x); else if (x === Infinity) s = '∞'; else if (o.maximumSignificantDigits) { s = String(+x.toPrecision(o.maximumSignificantDigits)); } else { s = x.toFixed(Math.min(mx, 100)); if (s.includes('.')) { let e = s.length; const lo = s.indexOf('.') + mn + (mn ? 1 : 0); while (e > lo && s[e - 1] === '0') e--; if (s[e - 1] === '.') e--; s = s.slice(0, e); } }
    let [a, b] = s.split('.'); if (o.minimumIntegerDigits) a = a.padStart(o.minimumIntegerDigits, '0'); if (o.useGrouping !== false && a.length > 3) a = a.replace(/\B(?=(\d{3})+$)/g, r ? '\u00a0' : ','); s = b ? a + (r ? ',' : '.') + b : a; s += suf;
    if (cur) { const c = CUR[o.currency] ?? o.currency; if (r) s += '\u00a0' + c; else pre = c; } else if (o.style === 'percent') s += r ? '\u00a0%' : '%'; else if (o.style === 'unit') s += '\u00a0' + o.unit; return (neg ? '-' : o.signDisplay === 'always' || o.signDisplay === 'exceptZero' && x ? '+' : '') + pre + s;
  }
  formatToParts(x) { return [{ type: 'literal', value: this.format(x) }]; } resolvedOptions() { return { locale: this.#l, numberingSystem: 'latn', style: 'decimal', maximumFractionDigits: 3, minimumFractionDigits: 0, ...this.#o }; }
}
const two = x => String(x).padStart(2, '0');
class DateTimeFormat {
  #l; #o; constructor(l, o = {}) { this.#l = loc(l); this.#o = { ...o }; const q = this.#o; if (!['weekday', 'year', 'month', 'day', 'hour', 'minute', 'second', 'dateStyle', 'timeStyle', 'fractionalSecondDigits', 'dayPeriod', 'timeZoneName'].some(k => q[k])) { const d = q[$.kind]; if (d !== 't') q.year = q.month = q.day = 'numeric'; if (d) { if (d !== 'd') q.hour = q.minute = q.second = 'numeric'; } } }
  formatToParts(d) {
    d = d === undefined ? new Date() : new Date(d); if (isNaN(d)) throw new RangeError('Invalid time value'); const o = this.#o, r = ru(this.#l), N = r ? RU : EN, u = /^(utc|gmt|etc\/utc)$/i.test(o.timeZone || '') ? 'UTC' : '', g = k => d['get' + u + k](), p = [], lit = value => p.push({ type: 'literal', value }), add = (type, value) => p.push({ type, value: String(value) });
    let { weekday: w, year: y, month: m, day: D, hour: h, minute: M, second: s } = o; const ds = o.dateStyle, ts = o.timeStyle; if (ds) { y = 'numeric'; D = 'numeric'; m = { full: 'long', long: 'long', medium: 'short', short: 'numeric' }[ds]; if (ds === 'full') w = 'long'; if (ds === 'short') y = '2-digit'; } if (ts) { h = M = 'numeric'; if (ts !== 'short') s = 'numeric'; }
    const wd = () => add('weekday', (w === 'long' ? N.d : N.w)[g('Day')]), yr = () => add('year', y === '2-digit' ? two(g('FullYear') % 100) : g('FullYear')), dy = z => add('day', z || D === '2-digit' ? two(g('Date')) : g('Date')), named = m === 'long' || m === 'short' || m === 'narrow', mo = z => { const i = g('Month'); add('month', named ? (m === 'long' ? D || !r ? N.m : N.M : N.s)[i] : z || m === '2-digit' ? two(i + 1) : i + 1); };
    if (r) { if (w) { wd(); if (D || m) lit(', '); } if (named) { if (D) { dy(); lit(' '); } mo(); if (y) { lit(' '); yr(); lit(' г.'); } } else { const q = []; if (D) q.push(() => dy(m)); if (m) q.push(() => mo(D || y)); if (y) q.push(yr); q.forEach((f, i) => { if (i) lit('.'); f(); }); } }
    else { if (w) { wd(); if (D || m) lit(', '); } if (named) { mo(); if (D) { lit(' '); dy(); } if (y) { lit(D ? ', ' : ' '); yr(); } } else { const q = []; if (m) q.push(mo); if (D) q.push(dy); if (y) q.push(yr); q.forEach((f, i) => { if (i) lit('/'); f(); }); } }
    if (h || M || s) { if (p.length) lit(', '); const h12 = o.hour12 ?? (o.hourCycle ? /^h1/.test(o.hourCycle) : !r); let H = g('Hours'); const pm = H >= 12; if (h12) H = H % 12 || 12; const q = []; if (h) q.push(['hour', h === '2-digit' || !h12 ? two(H) : H]); if (M) q.push(['minute', h || s ? two(g('Minutes')) : g('Minutes')]); if (s) q.push(['second', M ? two(g('Seconds')) : g('Seconds')]); q.forEach((x, i) => { if (i) lit(':'); add(...x); }); if (h12 && h) { lit(' '); add('dayPeriod', pm ? 'PM' : 'AM'); } } if (o.timeZoneName) { lit(' '); const z = u ? 0 : -d.getTimezoneOffset(); add('timeZoneName', z ? `GMT${z < 0 ? '-' : '+'}${Math.abs(z) / 60 | 0}${z % 60 ? ':' + two(Math.abs(z) % 60) : ''}` : 'GMT'); } return p;
  }
  get format() { return d => this.formatToParts(d).map(x => x.value).join(''); } formatRange(a, b) { return this.format(a) + ' – ' + this.format(b); } resolvedOptions() { return { locale: this.#l, calendar: 'gregory', numberingSystem: 'latn', timeZone: this.#o.timeZone || $.zone || 'UTC', ...this.#o }; }
}
class PluralRules { #l; #o; constructor(l, o = {}) { this.#l = loc(l); this.#o = o; } select(n) { n = Math.abs(n); if (this.#o.type === 'ordinal') { if (ru(this.#l)) return 'other'; const a = n % 10, b = n % 100; return a === 1 && b !== 11 ? 'one' : a === 2 && b !== 12 ? 'two' : a === 3 && b !== 13 ? 'few' : 'other'; } if (!ru(this.#l)) return n === 1 ? 'one' : 'other'; if (n % 1) return 'other'; const a = n % 10, b = n % 100; return a === 1 && b !== 11 ? 'one' : a >= 2 && a <= 4 && (b < 12 || b > 14) ? 'few' : 'many'; } resolvedOptions() { return { locale: this.#l, type: 'cardinal', pluralCategories: ru(this.#l) ? ['one', 'few', 'many', 'other'] : ['one', 'other'] }; } }
class RelativeTimeFormat { #l; #o; constructor(l, o = {}) { this.#l = loc(l); this.#o = o; } format(v, u) { u = u.replace(/s$/, ''); const r = ru(this.#l), n = Math.abs(v), f = new NumberFormat(this.#l).format(n), p = new PluralRules(this.#l).select(n); if (this.#o.numeric === 'auto' && u === 'day' && n < 2) return (r ? { '-1': 'вчера', 0: 'сегодня', 1: 'завтра' } : { '-1': 'yesterday', 0: 'today', 1: 'tomorrow' })[v]; if (!r) { const s = `${f} ${u}${p === 'one' ? '' : 's'}`; return v < 0 || Object.is(v, -0) ? s + ' ago' : 'in ' + s; } const w = { second: ['секунду', 'секунды', 'секунд'], minute: ['минуту', 'минуты', 'минут'], hour: ['час', 'часа', 'часов'], day: ['день', 'дня', 'дней'], week: ['неделю', 'недели', 'недель'], month: ['месяц', 'месяца', 'месяцев'], quarter: ['квартал', 'квартала', 'кварталов'], year: ['год', 'года', 'лет'] }[u][p === 'one' ? 0 : p === 'few' ? 1 : 2]; return v < 0 || Object.is(v, -0) ? `${f} ${w} назад` : `через ${f} ${w}`; } formatToParts(v, u) { return [{ type: 'literal', value: this.format(v, u) }]; } resolvedOptions() { return { locale: this.#l, numeric: 'always', style: 'long' }; } }
class ListFormat { #l; #o; constructor(l, o = {}) { this.#l = loc(l); this.#o = o; } format(a) { a = [...a]; const w = this.#o.type === 'disjunction' ? (ru(this.#l) ? 'или' : 'or') : ru(this.#l) ? 'и' : 'and'; return a.length < 2 ? a.join('') : a.slice(0, -1).join(', ') + (a.length > 2 && !ru(this.#l) ? ',' : '') + ` ${w} ` + a.at(-1); } }
class Collator { #o; constructor(l, o = {}) { this.#o = o; const s = o.sensitivity, i = s === 'base' || s === 'accent', num = o.numeric; this.compare = (a, b) => { a = String(a); b = String(b); if (i) { a = a.toLowerCase(); b = b.toLowerCase(); } if (num) { const x = a.match(/\d+|\D+/g) || [], y = b.match(/\d+|\D+/g) || []; for (let k = 0; k < x.length && k < y.length; k++) { const p = +x[k], q = +y[k], c = p === p && q === q ? p - q : x[k].localeCompare(y[k]); if (c) return Math.sign(c); } return Math.sign(x.length - y.length); } return a.localeCompare(b); }; } resolvedOptions() { return { locale: 'ru-RU', usage: 'sort', sensitivity: 'variant', ...this.#o }; } }
class Segmenter { #g; constructor(l, o = {}) { this.#g = o.granularity || 'grapheme'; } segment(input) { const g = this.#g, r = g === 'word' ? /[\p{L}\p{N}_]+|[^\p{L}\p{N}_]/gu : g === 'sentence' ? /[^.!?]+[.!?]*\s*/gu : /\p{Emoji}?(?:.|\n)[\u0300-\u036f\ufe0f\u200d]*/gu; return { *[iterator]() { for (const m of input.matchAll(g === 'grapheme' ? /(?:.|\n)[\u0300-\u036f\ufe0f]*(?:\u200d(?:.)[\ufe0f]*)*/gu : r)) yield { segment: m[0], index: m.index, input, isWordLike: /[\p{L}\p{N}]/u.test(m[0]) }; } }; } }
class DisplayNames { constructor(l, o) { this.o = o; } of(c) { return c; } }
const Intl = {}; for (const C of [NumberFormat, DateTimeFormat, PluralRules, RelativeTimeFormat, ListFormat, Collator, Segmenter, DisplayNames]) { const F = function (...a) { return Reflect.construct(C, a, new.target && new.target !== F ? new.target : C); }; Object.defineProperty(F, 'name', { value: C.name }); F.prototype = C.prototype; def(C.prototype, { constructor: F, [toStringTag]: 'Intl.' + C.name }); def(F, { supportedLocalesOf: l => [].concat(l ?? []) }); def(Intl, { [C.name]: F }); }
def(Intl, { getCanonicalLocales: l => [].concat(l ?? []), supportedValuesOf: () => [], [toStringTag]: 'Intl' }); Intl.Locale = class Locale { constructor(t) { this.baseName = String(t); [this.language, this.region] = this.baseName.split('-'); } toString() { return this.baseName; } maximize() { return this; } minimize() { return this; } }; def(Intl, { Locale: Intl.Locale }); def(G, { Intl });
def(Number.prototype, { toLocaleString(l, o) { return new NumberFormat(l, o).format(+this); } }); def(BigInt.prototype, { toLocaleString(l, o) { return new NumberFormat(l, o).format(BigInt(this)); } });
const dt = (d, l, o, k) => isNaN(d) ? 'Invalid Date' : new DateTimeFormat(l, { ...o, [$.kind]: k }).format(d); def(Date.prototype, { toLocaleString(l, o) { return dt(this, l, o, 'dt'); }, toLocaleDateString(l, o) { return dt(this, l, o, 'd'); }, toLocaleTimeString(l, o) { return dt(this, l, o, 't'); } });

// Копирование и кодировки
const clone = (v, seen) => {
  if (typeof v === 'function' || typeof v === 'symbol') throw new DOMException('could not be cloned.', 'DataCloneError'); if (typeof v !== 'object' || v === null) return v; if (seen.has(v)) return seen.get(v); const T = Object.prototype.toString.call(v).slice(8, -1); let r; const put = x => { seen.set(v, x); return x; };
  if (Array.isArray(v)) { r = put(new Array(v.length)); for (const k of Object.keys(v)) r[k] = clone(v[k], seen); return r; }
  switch (T) { case 'Date': return put(new Date(+v)); case 'RegExp': return put(new RegExp(v.source, v.flags)); case 'Map': r = put(new Map()); for (const [k, x] of [...v]) r.set(clone(k, seen), clone(x, seen)); return r; case 'Set': r = put(new Set()); for (const x of [...v]) r.add(clone(x, seen)); return r; case 'ArrayBuffer': return put(v.slice(0)); case 'Boolean': case 'Number': case 'String': return put(Object(v.valueOf())); case 'Error': r = put(new (G[v.name] || Error)(v.message)); r.stack = v.stack; return r; }
  if (ArrayBuffer.isView(v)) return put(new v.constructor(clone(v.buffer, seen), v.byteOffset, v.length ?? v.byteLength)); if ($.isNode?.(v)) throw new DOMException('could not be cloned.', 'DataCloneError'); r = put({}); for (const k of Object.keys(v)) r[k] = clone(v[k], seen); return r;
};
class DOMException extends Error { #n; constructor(m = '', n = 'Error') { super(m); this.#n = n; } get name() { return #n in this ? this.#n : 'DOMException'; } get code() { return { IndexSizeError: 1, HierarchyRequestError: 3, InvalidCharacterError: 5, NotFoundError: 8, NotSupportedError: 9, InvalidStateError: 11, SyntaxError: 12, SecurityError: 18, NetworkError: 19, AbortError: 20, QuotaExceededError: 22, TimeoutError: 23, DataCloneError: 25 }[this.#n] || 0; } }
const bytes = b => b === undefined ? new Uint8Array() : b instanceof Uint8Array ? b : ArrayBuffer.isView(b) ? new Uint8Array(b.buffer, b.byteOffset, b.byteLength) : new Uint8Array(b);
class TextEncoder { get encoding() { return 'utf-8'; } encode(s = '') { return $.utf8(String(s)); } encodeInto(s, d) { const b = $.utf8(String(s)), n = Math.min(b.length, d.length); d.set(b.subarray(0, n)); return { read: s.length, written: n }; } }
class TextDecoder { #e; #p; constructor(e = 'utf-8', o = {}) { this.#e = String(e).toLowerCase().trim(); if (this.#e === 'utf8') this.#e = 'utf-8'; this.fatal = !!o.fatal; this.ignoreBOM = !!o.ignoreBOM; } get encoding() { return this.#e; } decode(b, o) { b = bytes(b); if (this.#p) { const x = new Uint8Array(this.#p.length + b.length); x.set(this.#p); x.set(b, this.#p.length); b = x; this.#p = undefined; } if (o?.stream && this.#e === 'utf-8') { let i = b.length; for (let k = 1; k < 4 && k <= b.length; k++) { const c = b[b.length - k]; if (c >= 0xc0) { if ((c >= 0xf0 ? 4 : c >= 0xe0 ? 3 : 2) > k) i = b.length - k; break; } if (c < 0x80) break; } if (i < b.length) { this.#p = b.slice(i); b = b.subarray(0, i); } } return $.decode(b, this.#e, this.fatal); } }
const structuredClone = v => clone(v, new Map());

// Адреса: разбор — в Rust, здесь только обёртка
const parseQ = s => { const r = []; for (const p of s.split('&')) if (p) { const i = p.indexOf('='), d = x => $.unform(x); r.push(i < 0 ? [d(p), ''] : [d(p.slice(0, i)), d(p.slice(i + 1))]); } return r; };
class URLSearchParams {
  #l = []; #u; constructor(i = '', u) { if (u === $) { this.#u = i; this.#l = parseQ(i.search.slice(1)); return; } if (typeof i === 'object' && i !== null) { if (i[iterator]) for (const [k, v] of i) this.#l.push(['' + k, '' + v]); else for (const k of Object.keys(i)) this.#l.push([k, '' + i[k]]); } else { i = '' + i; this.#l = parseQ(i[0] === '?' ? i.slice(1) : i); } }
  #s() { if (this.#u) this.#u[$.q](this.toString()); } [$.re](s) { this.#l = parseQ(s); }
  append(k, v) { this.#l.push(['' + k, '' + v]); this.#s(); } delete(k, v) { this.#l = this.#l.filter(x => x[0] !== '' + k || v !== undefined && x[1] !== '' + v); this.#s(); } get(k) { const x = this.#l.find(x => x[0] === '' + k); return x ? x[1] : null; } getAll(k) { return this.#l.filter(x => x[0] === '' + k).map(x => x[1]); } has(k, v) { return this.#l.some(x => x[0] === '' + k && (v === undefined || x[1] === '' + v)); }
  set(k, v) { k = '' + k; const i = this.#l.findIndex(x => x[0] === k); if (i < 0) this.#l.push([k, '' + v]); else { this.#l[i][1] = '' + v; this.#l = this.#l.filter((x, j) => j <= i || x[0] !== k); } this.#s(); } sort() { this.#l.sort((a, b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0); this.#s(); } forEach(f, t) { for (const [k, v] of this.#l) f.call(t, v, k, this); }
  *entries() { for (const x of this.#l) yield [x[0], x[1]]; } *keys() { for (const x of this.#l) yield x[0]; } *values() { for (const x of this.#l) yield x[1]; } get size() { return this.#l.length; } toString() { return this.#l.map(x => $.form(x[0]) + '=' + $.form(x[1])).join('&'); } get [toStringTag]() { return 'URLSearchParams'; }
}
def(URLSearchParams.prototype, { [iterator]: URLSearchParams.prototype.entries });
class URL {
  #p; #q; constructor(u, b) { const p = $.url('' + u, b === undefined ? undefined : '' + b); if (!p) { const e = new TypeError('Failed to construct \'URL\': Invalid URL'); e.input = '' + u; throw e; } this.#p = p; }
  static canParse(u, b = undefined) { return !!$.url('' + u, b === undefined ? undefined : '' + b); } static parse(u, b) { return URL.canParse(u, b) ? new URL(u, b) : null; } static createObjectURL(b) { return $.blobURL(b); } static revokeObjectURL(u) { $.revoke(u); }
  #set(f) { const p = $.url(f(this.#p)); if (p) { this.#p = p; this.#q?.[$.re](p.search.slice(1)); } } [$.q](s) { const p = this.#p; this.#p = $.url(p.origin2 + p.pathname + (s ? '?' + s : '') + p.hash) || p; }
  get href() { return this.#p.href; } set href(v) { const p = $.url('' + v); if (!p) throw new TypeError('Invalid URL'); this.#p = p; this.#q?.[$.re](p.search.slice(1)); } get origin() { return this.#p.origin; } get protocol() { return this.#p.protocol; } set protocol(v) { v = String(v).replace(/:.*$/, ''); this.#set(p => v + p.href.slice(p.protocol.length - 1)); } get username() { return ''; } get password() { return ''; }
  get host() { return this.#p.host; } set host(v) { this.#set(p => p.protocol + '//' + v + p.pathname + p.search + p.hash); } get hostname() { return this.#p.hostname; } set hostname(v) { this.#set(p => p.protocol + '//' + v + (p.port ? ':' + p.port : '') + p.pathname + p.search + p.hash); } get port() { return this.#p.port; } set port(v) { this.#set(p => p.protocol + '//' + p.hostname + (v !== '' ? ':' + v : '') + p.pathname + p.search + p.hash); }
  get pathname() { return this.#p.pathname; } set pathname(v) { v = String(v).replace(/[?#]/g, encodeURIComponent); this.#set(p => p.origin2 + (v[0] === '/' ? '' : '/') + v + p.search + p.hash); } get search() { return this.#p.search; } set search(v) { v = String(v).replace(/^\?/, '').replaceAll('#', '%23'); this.#set(p => p.origin2 + p.pathname + (v ? '?' + v : '') + p.hash); } get hash() { return this.#p.hash; } set hash(v) { v = String(v).replace(/^#/, ''); this.#set(p => p.origin2 + p.pathname + p.search + (v ? '#' + v : '')); }
  get searchParams() { return this.#q ??= new URLSearchParams(this, $); } toString() { return this.href; } toJSON() { return this.href; } get [toStringTag]() { return 'URL'; }
}
def(G, { DOMException, TextEncoder, TextDecoder, URL, URLSearchParams, structuredClone });
$.def(globalThis, { btoa(s) { s = '' + s; const b = new Uint8Array(s.length); for (let i = 0; i < s.length; i++) { const c = s.charCodeAt(i); if (c > 255) throw new DOMException('The string to be encoded contains characters outside of the Latin1 range.', 'InvalidCharacterError'); b[i] = c; } return $.b64(b); }, atob(s) { s = ('' + s).replace(/[\t\n\f\r ]/g, '').replace(/={1,2}$/, ''); const b = /[^A-Za-z0-9+/]/.test(s) || s.length % 4 === 1 ? null : $.unb64(s); if (!b) throw new DOMException('The string to be decoded is not correctly encoded.', 'InvalidCharacterError'); let o = ''; for (let i = 0; i < b.length; i += 8192) o += String.fromCharCode(...b.subarray(i, i + 8192)); return o; } });
})
