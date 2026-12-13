// f.call / f.apply / bound functions: entered like plain calls (no native in between) -
// every result must match node.

function show(a, b, c) {
  return [typeof this === "object" && this !== null ? (this === globalThis ? "global" : JSON.stringify(this)) : String(this), a, b, c, arguments.length];
}
function strictShow(a, b) {
  "use strict";
  return [this === undefined ? "undefined" : this === null ? "null" : typeof this, a, b, arguments.length];
}
console.log("call", JSON.stringify(show.call({ t: 1 }, 1, 2, 3)));
console.log("call none", JSON.stringify(show.call()));
console.log("call null sloppy", JSON.stringify(show.call(null, "x")));
console.log("call null strict", JSON.stringify(strictShow.call(null, "x")));
console.log("call undefined strict", JSON.stringify(strictShow.call(undefined)));
console.log("call prim sloppy", typeof show.call(5)[0], JSON.stringify(strictShow.call(5)));

console.log("apply", JSON.stringify(show.apply({ t: 2 }, [4, 5])));
console.log("apply none", JSON.stringify(show.apply({ t: 3 })));
console.log("apply null list", JSON.stringify(show.apply({ t: 4 }, null)));
console.log("apply holes", JSON.stringify(show.apply(null, [1, , 3])));
console.log("apply array-like", JSON.stringify(show.apply(null, { length: 2, 0: "x", 1: "y" })));
console.log("apply extra args", JSON.stringify(show.apply(null, [7], "ignored")));
function viaArgs() { return show.apply(this, arguments); }
console.log("apply arguments", JSON.stringify(viaArgs.call({ q: 1 }, "a", "b")));
function viaGetterArgs() {
  Object.defineProperty(arguments, 0, { get() { return "got"; } });
  return show.apply(null, arguments);
}
console.log("apply arguments getter", JSON.stringify(viaGetterArgs("orig", 2)));
function rest(...r) { return r.length + ":" + r.join(","); }
console.log("apply rest", rest.apply(null, [1, 2, 3, 4]), rest.call(null), rest.call(null, 9));

const obj = { n: "o", m(x) { return this.n + x; } };
const b1 = obj.m.bind({ n: "B" });
console.log("bound", b1("!"), b1.call({ n: "C" }, "?"), b1.apply({ n: "D" }, ["#"]));
const b2 = show.bind({ k: 1 }, "p1");
console.log("bound partial", JSON.stringify(b2("p2")), JSON.stringify(b2()));
const b3 = b2.bind({ ignored: true }, "p2b");
console.log("bound of bound", JSON.stringify(b3("p3")));
console.log("bound method call", JSON.stringify({ x: b2 }.x("y")));
function Ctor(a, b) { this.a = a; this.b = b; }
const BC = Ctor.bind(null, "A");
const inst = new BC("B");
console.log("new bound", JSON.stringify(inst), inst instanceof Ctor);
const arrow = (a) => [typeof this, a];
console.log("arrow call", JSON.stringify(arrow.call({ z: 1 }, 5)), JSON.stringify(arrow.bind({ z: 2 })(6)));
console.log("call.call", JSON.stringify(Function.prototype.call.call(show, { cc: 1 }, "u")));
console.log("apply.call", JSON.stringify(Function.prototype.apply.call(show, { ac: 1 }, ["v", "w"])));
console.log("call bound", JSON.stringify(b2.call({ no: 1 }, "q")));

// errors through call / apply / bound
function thrower(m) { throw new Error("boom " + m + " " + (this && this.w)); }
try { thrower.call({ w: "W" }, 1); } catch (e) { console.log("caught", e.message); }
try { thrower.apply({ w: "X" }, [2]); } catch (e) { console.log("caught", e.message); }
try { thrower.bind({ w: "Y" })(3); } catch (e) { console.log("caught", e.message); }
function fin() {
  try { return thrower.call({ w: "Z" }, 4); } catch (e) { return "inner " + e.message; } finally { console.log("finally ran"); }
}
console.log(fin());
class K { constructor() { this.v = 1; } meth(a) { return this.v + a; } }
try { K.call({}); } catch (e) { console.log("class call", e.constructor.name); }
console.log("method call", K.prototype.meth.call({ v: 10 }, 5));
function* gen(a) { yield this.g; yield a; }
console.log("generator call", JSON.stringify([...gen.call({ g: "G" }, "A")]));
async function af(a) { return [this.af, a]; }
af.apply({ af: "AF" }, ["x"]).then((v) => console.log("async apply", JSON.stringify(v)));
console.log("not a function", (() => { try { Function.prototype.call.call({}); } catch (e) { return e.constructor.name; } })());
console.log("native via call", Math.max.call(null, 1, 9, 3), Array.prototype.join.call(["a", "b"], "-"));

// deep recursion through call and apply
function depthCall(n) { return n === 0 ? 0 : 1 + depthCall.call(null, n - 1); }
function depthApply(n) { return n === 0 ? 0 : 1 + depthApply.apply(null, [n - 1]); }
console.log("depth", depthCall(1000), depthApply(1000));

// a page that replaces Function.prototype.call sees its own function used
const realCall = Function.prototype.call;
let seen = 0;
Function.prototype.call = function (t, ...a) { seen++; return realCall.apply(this, [t, ...a]); };
show.call({ r: 1 }, 1);
Function.prototype.call = realCall;
console.log("replaced call used", seen);

// lengths and names of bound functions stay
console.log("bound props", b2.name, b2.length, b3.name, b3.length);
