function* gen() { const x = yield 1; console.log("got", x); yield x * 2; return "done"; }
const g = gen(); console.log(g.next(), g.next(5), g.next(), g.next());
function* inf() { let i = 0; while (true) yield i++; }
const it = inf(); console.log(it.next().value, it.next().value, it.next().value);
function* deleg() { yield* [1, 2]; yield* gen2(); } function* gen2() { yield "a"; yield "b"; }
console.log([...deleg()]);
const obj = { *[Symbol.iterator]() { yield 10; yield 20; } }; console.log([...obj], Array.from(obj));
for (const [k, v] of Object.entries({ a: 1, b: 2 })) console.log(k, v);
for (const ch of "hi") console.log(ch);
for (const x of new Set([1, 2])) console.log("set", x);
for (const [k, v] of new Map([[1, "one"]])) console.log("map", k, v);
const [a, , b = 5, ...rest] = [1, 2, undefined, 4, 5]; console.log(a, b, rest);
const { x, y: { z = 3 } = {}, ...others } = { x: 1, p: 2, q: 3 }; console.log(x, z, others);
let m, n; [m, n] = [n, m] = [1, 2]; console.log(m, n);
function* take(n, it) { for (const x of it) { if (n-- <= 0) return; yield x; } } console.log([...take(3, inf())]);
const gi = gen(); gi.next(); try { gi.throw(new Error("thrown in")); } catch (e) { console.log("gen throw", e.message); }
const gr = gen(); console.log(gr.return(7), gr.next());
class Tree { constructor(v, kids = []) { this.v = v; this.kids = kids; } *[Symbol.iterator]() { yield this.v; for (const k of this.kids) yield* k; } }
console.log([...new Tree(1, [new Tree(2, [new Tree(3)]), new Tree(4)])]);
for (const k in { a: 1, b: 2, __proto__: { c: 3 } }) console.log("in", k);
for (const i in [7, 8]) console.log("idx", typeof i, i);
