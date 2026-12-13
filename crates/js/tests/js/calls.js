// Calls and the value stack (R4.3): arguments, locals, unwinding, generators, callbacks.
var out = [];
function log() { out.push(Array.prototype.slice.call(arguments).join(" ")); }

// fewer / more arguments than parameters, arguments object, rest, defaults
function f3(a, b, c) { return [a, b, c, arguments.length].join(","); }
log("args", f3(1), f3(1, 2, 3, 4), f3());
function rest(a, ...r) { return a + ":" + r.join("|") + ":" + arguments.length; }
log("rest", rest(1, 2, 3), rest(), rest(5));
function defs(a, b = a * 2, c = b + 1) { return [a, b, c].join(","); }
log("defaults", defs(1), defs(1, 5), defs(1, undefined, 0));
function strictArgs(a) { "use strict"; a = 9; return arguments[0] + " " + a + " " + arguments.length; }
log("strict arguments", strictArgs(1, 2));

// values under a call stay intact: the call sits in the middle of an expression
function id(x) { return x; }
function two(a, b) { return a * 10 + b; }
log("expr", 1 + id(2) * 3 + two(id(4), id(5)) - id(id(id(6))));
var arr = [id(1), [id(2), id(3)], { k: id(4), m: two(5, id(6)) }];
log("nested", JSON.stringify(arr));

// method calls: this, and the receiver below the arguments
var o = { v: 7, get(a, b) { return this.v + (a || 0) + (b || 0); } };
log("method", o.get(), o.get(1), o.get(1, 2), [o.get(3)].concat(o.get(4, 5)));
var sloppy = function () { return typeof this; };
var strict = function () { "use strict"; return typeof this; };
log("this", sloppy(), strict(), sloppy.call(5), strict.call(5), strict.call(undefined));

// spread calls
function sum() { var s = 0; for (var i = 0; i < arguments.length; i++) s += arguments[i]; return s; }
var nums = [1, 2, 3, 4];
log("spread", sum(...nums), sum(0, ...nums, 10), o.get(...[1, 2]), Math.max(...nums), sum(...[]));
var holes = [1, , 3];
log("spread holes", sum(...holes.map(function (x) { return x || 0; })), [...holes].length);
function Pt(x, y) { this.x = x; this.y = y; }
var pt = new Pt(...[3, 4]);
log("new spread", pt.x, pt.y, pt instanceof Pt);

// deep recursion and the stack limit
function depth(n) { return n === 0 ? 0 : 1 + depth(n - 1); }
log("depth 300", depth(300));
function forever(n) { return forever(n + 1) + 1; }
var caught = "none";
try { forever(0); } catch (e) { caught = e instanceof RangeError ? "RangeError" : String(e); }
log("too deep", caught, "after", depth(50), two(1, 2));
var again = 0;
for (var t = 0; t < 3; t++) { try { forever(0); } catch (e) { again++; } }
log("too deep again", again, sum(1, 2, 3));

// exceptions through frames: the stack below the handler is kept
function thrower(n) { if (n === 0) throw new Error("bottom"); return thrower(n - 1) + 1; }
function catcher() {
  var a = 1, b = 2;
  var r = [a, b];
  try { r.push(thrower(20)); } catch (e) { r.push(e.message); }
  r.push(a + b);
  return r.join(",");
}
log("unwind", catcher(), 10 + id(catcher().length));
function finallyOrder() {
  var s = [];
  function inner() { try { s.push("t"); throw 1; } finally { s.push("f"); } }
  try { inner(); } catch (e) { s.push("c" + e); }
  return s.join("");
}
log("finally", finallyOrder());
function retInFinally() { try { return "try"; } finally { out.push("finally ran"); } }
log("return through finally", retInFinally());
function nestedTry() {
  var r = [];
  for (var i = 0; i < 3; i++) {
    try {
      try { if (i === 1) throw "x" + i; r.push("ok" + i); } finally { r.push("f" + i); }
    } catch (e) { r.push("c:" + e); }
  }
  return r.join(" ");
}
log("nested try", nestedTry());

// callbacks from native code
log("map", [1, 2, 3].map(function (x, i) { return x * 10 + i; }).join(","));
log("reduce", [1, 2, 3, 4].reduce(function (a, b) { return a + b; }, 100));
log("sort", [5, 1, 4, 2, 3].sort(function (a, b) { return id(a) - id(b); }).join(""));
var cbErr = "none";
try { [1, 2, 3].forEach(function (x) { if (x === 2) throw new TypeError("cb " + x); }); } catch (e) { cbErr = e.message; }
log("callback throw", cbErr, [4, 5].map(id).join(""));
log("call/apply/bind", two.call(null, 1, 2), two.apply(null, [3, 4]), two.bind(null, 5)(6), sum.apply(null, nums));
var getterObj = { get g() { return id(41) + 1; }, set s(v) { this._s = two(v, 1); } };
getterObj.s = 3;
log("accessors", getterObj.g, getterObj._s, 1 + getterObj.g * 2);
log("toString in +", "x" + { toString: function () { return id("y"); } } + "z");

// closures and captured variables across calls
function counter() { var c = 0; return function (d) { c += d; return c; }; }
var ctr = counter();
ctr(1); ctr(2);
log("closure", ctr(3), counter()(5));
var adders = [];
for (let i = 0; i < 3; i++) adders.push(function (x) { return x + i; });
log("let in loop", adders.map(function (a) { return a(10); }).join(","));
log("arrows", [1, 2].map((x) => x * 2).join(","), (() => typeof this)());

// classes and constructors
class A { constructor(x) { this.x = x; } m() { return "A" + this.x; } }
class B extends A { constructor(x, y) { super(x + 1); this.y = y; } m() { return super.m() + "B" + this.y; } }
log("classes", new B(1, 2).m(), new A(5).m());
function RetObj() { this.a = 1; return { b: 2 }; }
function RetPrim() { this.a = 1; return 5; }
log("ctor returns", JSON.stringify(new RetObj()), JSON.stringify(new RetPrim()));
var classErr = "none";
try { A(1); } catch (e) { classErr = e.constructor.name; }
log("class call", classErr);

// generators: arguments, locals and try blocks survive a yield
function* gen(a, b) {
  var local = a + b;
  try {
    var x = yield local;
    var y = yield x + local;
    yield [x, y, arguments.length].join("/");
  } finally {
    out.push("gen finally " + local);
  }
}
var g = gen(1, 2, 3);
log("gen", g.next().value, g.next(10).value, g.next(20).value, g.next().done);
function* genThrow() { try { yield 1; } catch (e) { yield "caught " + e; } yield "after"; }
var gt = genThrow();
log("gen throw", gt.next().value, gt.throw("boom").value, gt.next().value, gt.next().done);
function* deepGen(n) { if (n > 0) yield* deepGen(n - 1); yield n; }
log("yield*", Array.from(deepGen(5)).join(""));
function* mid() { var r = 1 + (yield id(2)) * 3; return r; }
var gm = mid();
log("yield in expression", gm.next().value, JSON.stringify(gm.next(4)));
log("spread gen", sum(...gen(1, 1)));

// async functions
async function slow(x) { await null; return x * 2; }
async function chain() {
  var a = await slow(1);
  var b = 0;
  try { await Promise.reject(new Error("no")); } catch (e) { b = e.message; }
  var c = [];
  for (var i = 0; i < 3; i++) c.push(await slow(i));
  return [a, b, c.join("")].join(" ");
}
chain().then(function (r) {
  log("async", r);
  return Promise.all([slow(5), slow(6)]);
}).then(function (v) {
  log("async all", v.join(","));
  for (var i = 0; i < out.length; i++) console.log(out[i]);
});
