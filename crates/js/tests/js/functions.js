function add(a, b = 10) { return a + b; }
console.log(add(1), add(1, 2), add.length, add.name);
const mul = (a, b) => a * b;
console.log(mul(3, 4), mul.name);
function counter() { let c = 0; return { inc: () => ++c, get: () => c }; }
const c1 = counter(), c2 = counter();
c1.inc(); c1.inc(); c2.inc();
console.log(c1.get(), c2.get());
function rest(a, ...r) { return a + ":" + r.join(","); }
console.log(rest(1, 2, 3, 4), rest(1));
function args() { return arguments.length + " " + Array.prototype.slice.call(arguments).join("-"); }
console.log(args(1, 2, 3));
console.log(Math.max(...[1, 5, 3]), [..."abc"], [...[1, 2], ...[3]]);
const o = { name: "o", greet() { return "hi " + this.name; }, arrow: () => typeof this };
console.log(o.greet(), o.arrow());
const g = o.greet; try { g(); } catch (e) { console.log("err", e instanceof TypeError); }
console.log(o.greet.call({ name: "other" }), o.greet.apply({ name: "ap" }, []));
const bound = o.greet.bind({ name: "bound" }); console.log(bound(), bound.name);
var fns = []; for (let i = 0; i < 3; i++) fns.push(() => i); console.log(fns.map(f => f()));
var fns2 = []; for (var j = 0; j < 3; j++) fns2.push(() => j); console.log(fns2.map(f => f()));
(function iife() { console.log("iife", typeof iife); })();
const fact = function f(n) { return n <= 1 ? 1 : n * f(n - 1); }; console.log(fact(10));
function hoisted() { return inner(); function inner() { return "inner"; } } console.log(hoisted());
console.log(typeof notDefinedYet); var notDefinedYet = 1;
try { tdz; let tdz = 1; } catch (e) { console.log(e.name, e.message); }
function outer() { var self = this; return [typeof self, (() => this === self)()]; } console.log(outer.call({}));
const recur = n => n === 0 ? 0 : 1 + recur(n - 1); console.log(recur(1000));
function defaults({ a = 1, b: { c } = { c: 2 } } = {}, [d, e = 5] = []) { return [a, c, d, e]; }
console.log(defaults(), defaults({ a: 9, b: { c: 8 } }, [7]));
console.log((function () { "use strict"; return this; })());
console.log(new Function("a", "b", "return a + b")(2, 3));
function Point(x, y) { this.x = x; this.y = y; } Point.prototype.len = function () { return Math.sqrt(this.x * this.x + this.y * this.y); };
const p = new Point(3, 4); console.log(p.len(), p instanceof Point, p.constructor === Point, Object.keys(p));
