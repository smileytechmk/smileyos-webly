// Garbage made inside long-running scripts: run with GC_STRESS=1 (a collection at every safe
// point) and compare with node. Every value printed must survive the collections.

function garbage(n) {
  let keep = null;
  for (let i = 0; i < n; i++) {
    const o = { i, a: [i, i + 1], s: "x" + i };
    if (i % 1000 === 0) keep = o;
  }
  return keep;
}
console.log("loop", JSON.stringify(garbage(5000)));

// a closure per step, kept in an array
const fns = [];
for (let i = 0; i < 200; i++) fns.push(() => ({ v: i * 2 }));
let sum = 0;
for (const f of fns) sum += f().v;
console.log("closures", sum);

// getters / setters / Proxy traps that allocate
const g = {
  get big() { return { list: [1, 2, 3].map((x) => ({ x })) }; },
  set big(v) { this._v = { wrapped: v }; },
};
g.big = { a: 1 };
console.log("getter", JSON.stringify(g.big), JSON.stringify(g._v));
const p = new Proxy({}, {
  get(t, k) { return { key: String(k), arr: new Array(5).fill(k) }; },
  set(t, k, v) { t[k] = { boxed: [v] }; return true; },
});
p.q = 7;
console.log("proxy", JSON.stringify(p.zz));

// natives that call back: map / sort / replace / reduce / Array.from
const nums = Array.from({ length: 300 }, (_, i) => ({ n: (i * 7919) % 300 }));
nums.sort((a, b) => { const t = [a.n, b.n]; return t[0] - t[1]; });
console.log("sort", nums[0].n, nums[299].n);
console.log("replace", "a-b-c-d".replace(/-/g, (m) => ({ m }).m + "+"));
console.log("reduce", nums.reduce((acc, o) => ({ s: acc.s + o.n }), { s: 0 }).s);
console.log("map", JSON.stringify(nums.slice(0, 3).map((o) => [o.n, { d: o.n * 2 }])));

// .call / .apply / bound functions
function Pt(x, y) { this.x = x; this.y = y; this.tag = { made: [x, y] }; }
function Pt3(x, y, z) { Pt.call(this, x, y); this.z = { deep: { z } }; }
const pts = [];
for (let i = 0; i < 300; i++) pts.push(new Pt3(i, i + 1, i + 2));
console.log("call", JSON.stringify(pts[150]));
const bound = function (a, b) { return { me: this.name, a, b }; }.bind({ name: "b" }, 1);
console.log("bound", JSON.stringify(bound(2)));
console.log("apply", Math.max.apply(null, nums.map((o) => o.n)));

// arguments, spread, destructuring, rest
function args() { return Array.prototype.slice.call(arguments).map((x) => [x]); }
const [d1, { e: [d2] }, ...rest] = [1, { e: [2] }, 3, 4, 5];
console.log("args", JSON.stringify(args(...[1, 2, 3])), d1, d2, JSON.stringify(rest));

// try / finally with values in flight
function tf() {
  try {
    garbage(2000);
    return { from: "try", list: [1, 2] };
  } finally {
    garbage(2000);
  }
}
console.log("finally", JSON.stringify(tf()));

// for-in / for-of over Map / Set with changes on the way
const m = new Map();
for (let i = 0; i < 100; i++) m.set("k" + i, { i });
let seen = 0;
for (const [k, v] of m) {
  if (v.i % 3 === 0) m.delete("k" + (v.i + 1));
  garbage(50);
  seen++;
}
console.log("map iter", seen, m.size);
const obj = {};
for (let i = 0; i < 50; i++) obj["p" + i] = { i };
let keys = 0;
for (const k in obj) { garbage(30); keys++; }
console.log("for-in", keys);

// generators
function* gen(n) { for (let i = 0; i < n; i++) yield { i, g: garbage(20) }; }
let gs = 0;
for (const x of gen(100)) gs += x.i;
console.log("generator", gs);

// classes, private fields, super
class A { #s = { secret: [1] }; constructor(v) { this.v = { v }; } get s() { return this.#s; } }
class B extends A { constructor(v) { super(v); this.w = [garbage(100)]; } }
const bs = [];
for (let i = 0; i < 50; i++) bs.push(new B(i));
console.log("classes", JSON.stringify(bs[49].v), JSON.stringify(bs[49].s));

// JSON round trips
let big = [];
for (let i = 0; i < 200; i++) big.push({ i, t: "s" + i, a: [i, { j: i }] });
const back = JSON.parse(JSON.stringify(big));
console.log("json", back.length, JSON.stringify(back[123]));

// promises: discarded derived promises, thenables, async functions, await chains
let order = [];
Promise.resolve(1).then((v) => { garbage(500); return { v: v + 1 }; }).then((o) => order.push("then " + o.v));
const thenable = { then(res) { garbage(300); res({ from: "thenable" }); } };
Promise.resolve(thenable).then((o) => order.push("thenable " + o.from));
async function chain(n) {
  let acc = [];
  for (let i = 0; i < n; i++) {
    await null;
    acc.push({ i, junk: garbage(100) });
  }
  return acc.length;
}
chain(30).then((n) => order.push("async " + n));
async function inner() { garbage(1000); return { done: [true] }; }
(async () => {
  const r = await inner();
  order.push("inner " + JSON.stringify(r));
  const all = await Promise.all([1, 2, 3].map(async (x) => { await null; return { x: x * 10, g: garbage(200) }; }));
  order.push("all " + all.map((o) => o.x).join(","));
})();
queueMicrotask(() => { garbage(800); order.push("microtask"); });
let ticks = 0;
(function wait() {
  if (++ticks < 300) Promise.resolve().then(wait);
  else console.log("order", JSON.stringify(order.sort()));
})();

// WeakMap entries survive (keys reachable)
const wm = new WeakMap();
const wkeys = [];
for (let i = 0; i < 100; i++) { const k = { i }; wkeys.push(k); wm.set(k, { val: i * 3 }); }
garbage(3000);
console.log("weakmap", wm.get(wkeys[77]).val);

// typed arrays and buffers
const u = new Uint8Array(1000);
for (let i = 0; i < 1000; i++) { u[i] = i & 255; garbage(2); }
const dv = new DataView(u.buffer);
console.log("typed", dv.getUint32(100), u.subarray(10, 14).join(","));

// a long string build with intermediate objects
let txt = "";
for (let i = 0; i < 300; i++) txt += [i, { a: i }].length;
console.log("string", txt.length);

// errors with stacks made during collections
let caught = [];
for (let i = 0; i < 20; i++) {
  try { null.x; } catch (e) { caught.push(e.constructor.name); garbage(50); }
}
console.log("errors", caught.length, caught[0]);
