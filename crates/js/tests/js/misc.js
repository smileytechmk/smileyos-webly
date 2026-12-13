const o = { a: { b: null } }; console.log(o?.a?.b?.c, o.x?.y.z, o.a?.["b"], o.f?.(), o.a.b ?? "default", 0 ?? 1, "" || "or", 1 && 2);
let n = null; n ??= 5; let t = 1; t ||= 9; let u = 1; u &&= 3; console.log(n, t, u);
const tag = (s, ...v) => s.raw.join("|") + v.join(","); console.log(tag`a${1}b${2}c`, `line1
line2 ${1 + 1}`);
console.log([1, 2, 3].includes(2), "abc".at(-1), Object.hasOwn({ x: 1 }, "x"), [1, 2, 3].findLastIndex(x => x < 3));
var getset = { _v: 1, get v() { return this._v * 10; }, set v(x) { this._v = x; } }; getset.v = 5; console.log(getset.v);
const comp = { ["k" + 1]: 1, [Symbol.toStringTag]: "Custom" }; console.log(comp.k1, String(comp));
console.log(Object.prototype.toString.call([]), Object.prototype.toString.call(null), Object.prototype.toString.call(new Date(0)));
const sym = Symbol("s"); const withSym = { [sym]: 1, regular: 2 }; console.log(Object.keys(withSym), withSym[sym]);
console.log(0.1 * 3, 1 / 0, -1 / 0, 0 / 0, 2 ** -1, (-8) ** (1 / 3), 9007199254740993);
console.log([1, 2, 3].toString(), String({}), `${[1, 2]}`, `${{ toString() { return "custom" } }}`);
console.log(isNaN("abc"), isFinite("12"), [NaN].indexOf(NaN), [NaN].includes(NaN));
const date = new Date(2024, 0, 15, 10, 30); console.log(date.getFullYear(), date.getMonth(), date.getDay(), date.getHours());
console.log("%s is %d years", "Bob", 42);
console.log([3, 20, 100].sort(), ["b", undefined, "a"].sort());
var x = 10; { let x = 20; console.log(x); } console.log(x);
console.log(((a, b) => a + b).toString());
console.log(Array.prototype.concat.call([1], [2], 3), [].concat([1, [2]]));
console.log(Number("0b101"), Number("0o17"), +"1e3", +[], +[5], +{}, +"", +" \n");
console.log(new Boolean(false) ? "truthy" : "falsy", new Number(5) + 1, new String("ab").length);
const deep = { l1: { l2: { l3: [1, 2, { l4: "deep" }] } } }; console.log(deep.l1.l2.l3[2].l4, JSON.stringify(deep));
let counter = 0; const inc = () => counter++; inc(); inc(); console.log(counter);
console.log(Array.from(new Map([[1, 2]]).entries()), [..."ab"].entries().next());
console.log(parseInt("  -42"), parseInt("101", 2), (12.345).toPrecision(3), (0.000123).toExponential(2));
console.log([0, -0].map(x => Object.is(x, -0)), Math.max(-0, 0), 1 / Math.min(0, -0));
var re = /a(b)?/g, s = "abac", mm; while ((mm = re.exec(s)) !== null) console.log(mm[0], mm[1], mm.index, re.lastIndex);
console.log("aBc".replace(/b/i, "$&$&"), "x".replace("x", "$$"), "abc".replace(/(?<l>b)/, "[$<l>]"));
console.log("2021-01-02".split("-").map(Number), "a,b,,c".split(","), "abc".split(""), "".split(","));
(function(){
const t = { n: 0 };
const p = new Proxy(t, { set(tg, k, v, r) { const ok = Reflect.set(tg, k, v, r); console.log("set", k, v, ok); return ok; }, get(tg, k, r) { return Reflect.get(tg, k, r); } });
p.n++;
console.log(t.n, p.n, Object.keys(p));
const p2 = new Proxy({a:1}, {});
Reflect.set({}, "x", 5, p2); console.log(p2.x);
const o = {}; Reflect.set({}, "y", 3, o); console.log(o.y);
})();
(function(){
var o = { n: 1 };
with (o) { var f = () => n++; var g = function(){ return n * 10; }; }
f(); console.log(o.n, g());
var F = new Function("_ctx", "with (_ctx) { return { click: $event => (n++), get: () => n } }");
var r = F(o); r.click(); console.log(o.n, r.get());
const AsyncFunction = Object.getPrototypeOf(async function(){}).constructor;
var af = new AsyncFunction("__self", "scope", "with (scope) { __self.result = n + 100 }; __self.finished = true; return __self.result;");
var self = {}; af(self, o).then(v => console.log("async", v, self.finished));
})();
