// Collections under natives that call back into scripts (forEach / map / filter / reduce /
// sort / Array.from / Map.forEach / generators / async starts / fn.call / Reflect.apply):
// run with GC_STRESS=1 and compare with node - every object a native holds across its
// callback must survive.

function churn(k) {
  let last = null;
  for (let i = 0; i < 60; i++) last = { k, i, a: [i, i + 1, i + 2], s: "s" + i };
  return last;
}

// map: the results so far live only in the native
const m = Array.from({ length: 400 }, (_, i) => i).map((i) => { churn(i); return { i, sq: i * i }; });
console.log("map", m.length, m[0].sq, m[399].sq, m.every((o, i) => o.i === i && o.sq === i * i));

// filter keeps the picked values
const f = m.filter((o) => { churn(o.i); return o.i % 3 === 0; });
console.log("filter", f.length, f[1].i, f[f.length - 1].i);

// forEach / some / every / find with a temporary array as `this`
let seen = 0;
[{ a: 1 }, { a: 2 }, { a: 3 }].forEach((o, i, arr) => { churn(i); seen += o.a + arr.length; });
console.log("forEach", seen, [5, 6, 7].some((x) => { churn(x); return x === 7; }), [5, 6, 7].every((x) => { churn(x); return x > 4; }));
console.log("find", [{ v: 1 }, { v: 2 }].find((o) => { churn(o.v); return o.v === 2; }).v, [1, 2, 3].findIndex((x) => { churn(x); return x === 3; }));

// reduce with an object accumulator
const red = m.reduce((acc, o) => { churn(o.i); acc.list.push(o.sq); acc.sum += o.i; return acc; }, { list: [], sum: 0 });
console.log("reduce", red.sum, red.list.length, red.list[10]);

// sort: the values live only in the native's list while the comparator runs
const objs = Array.from({ length: 300 }, (_, i) => ({ n: (i * 7919) % 301, tag: "t" + i }));
objs.sort((a, b) => { churn(a.n); return a.n - b.n; });
let ok = true;
for (let i = 1; i < objs.length; i++) if (objs[i - 1].n > objs[i].n || typeof objs[i].tag !== "string") ok = false;
console.log("sort", ok, objs[0].n, objs[299].n, objs.map((o) => o.tag).filter((t) => t[0] !== "t").length);
const sorted2 = objs.map((o) => o.n).toSorted((a, b) => { churn(a); return b - a; });
console.log("toSorted", sorted2[0], sorted2[299]);

// Array.from over an iterator with a map function
function* gen(n) { for (let i = 0; i < n; i++) { churn(i); yield { g: i, box: [i] }; } }
const fromGen = Array.from(gen(150), (o, i) => { churn(i); return { g: o.g, b: o.box[0] * 2 }; });
console.log("from", fromGen.length, fromGen[149].g, fromGen[149].b);

// generators driven by next() (the body collected like the code that calls it)
const it = gen(1000);
let gs = 0, last = null;
for (let r = it.next(); !r.done; r = it.next()) { gs += r.value.g; last = r.value.box; }
console.log("generator", gs, last[0]);
const spread = [...gen(50)].map((o) => o.g);
console.log("spread", spread.length, spread[49]);

// Map / Set forEach while garbage piles up (the table must not be squeezed under the walk)
const mp = new Map();
for (let i = 0; i < 200; i++) mp.set("k" + i, { v: i });
for (let i = 0; i < 150; i++) mp.delete("k" + i);
let ms = 0, mc = 0;
mp.forEach((v, k, map) => { churn(v.v); ms += v.v; mc++; if (map !== mp) ms = -1; });
console.log("map forEach", mc, ms);
const st = new Set();
for (let i = 0; i < 100; i++) st.add({ i });
let sc = 0;
st.forEach((o) => { churn(o.i); sc += o.i; });
console.log("set forEach", sc);

// fn.call / apply / Reflect.apply from natives
function add(a, b) { churn(a); return { r: this.base + a + b }; }
console.log("call", [[1, 2], [3, 4]].map((p) => add.call({ base: 10 }, p[0], p[1]).r).join(","), Reflect.apply(add, { base: 1 }, [2, 3]).r, add.apply({ base: 5 }, [1, 1]).r);

// async functions started from script code
async function work(i) { churn(i); const o = { i, d: [i] }; await null; churn(i); return o.d[0] + 1; }
Promise.all([1, 2, 3].map((i) => work(i))).then((r) => console.log("async", r.join(",")));

// a sort comparator that itself uses map / reduce
const nested = Array.from({ length: 80 }, (_, i) => ({ k: [(i * 31) % 80] }));
nested.sort((a, b) => [a, b].map((o) => o.k[0]).reduce((x, y) => x - y));
console.log("nested", nested[0].k[0], nested[79].k[0]);

// JSON reviver / replacer
const parsed = JSON.parse(JSON.stringify({ a: [1, 2, { b: 3 }], c: "x" }), (k, v) => { churn(0); return typeof v === "number" ? { n: v } : v; });
console.log("reviver", JSON.stringify(parsed));
console.log("replacer", JSON.stringify({ a: 1, b: [2, 3] }, (k, v) => { churn(1); return typeof v === "number" ? v * 2 : v; }));

// the executor of new Promise (its run collected like the code that made the promise)
const made = [];
for (let i = 0; i < 5; i++) made.push(new Promise((res) => { churn(i); res({ i, big: churn(i) }); }));
Promise.all(made).then((r) => console.log("executor", r.map((o) => o.i).join(","), r[4].big.i));
class P2 extends Promise {}
new P2((res) => { churn(9); res([1, 2, 3].map((x) => ({ x }))); }).then((v) => console.log("subclass", v.length, v[2].x));

// replace with a function (string and regexp patterns)
const rep1 = "a-b-c-d-e".replace("-", (m, i) => { churn(i); return "[" + i + "]"; });
const rep2 = "x1y22z333".replace(/\d+/g, (m, i, str) => { churn(i); return "<" + m.length + ":" + i + ">"; });
const rep3 = "k=v;a=b".replace(/(\w)=(\w)/g, (m, k, v, i) => { churn(i); return v + "=" + k; });
console.log("replace", rep1, rep2, rep3, "aXbXc".replaceAll("X", (m, i) => { churn(i); return String(i); }));
