function run() {
  function P(x, y) { this.x = x; this.y = y; }
  P.prototype.len2 = function () { return this.x * this.x + this.y * this.y; };
  var acc = 0;
  var p = new P(3, 4);
  for (var i = 0; i < 5000000; i++) { acc += p.len2(); p.x = i & 7; }
  return acc;
}
var t0 = Date.now(); var acc = run();
console.log("method+prop(fn) 5M: " + (Date.now() - t0) + " ms acc=" + acc);
function run2() {
  var o = { a: 1, b: 2, c: 3, d: 4 };
  var s = 0;
  for (var i = 0; i < 10000000; i++) { s += o.a + o.b + o.c + o.d; }
  return s;
}
t0 = Date.now(); acc = run2();
console.log("getprop x4 10M: " + (Date.now() - t0) + " ms acc=" + acc);
function run3() {
  var o = { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8, i: 9, j: 10, k: 11, l: 12 };
  var s = 0;
  for (var i = 0; i < 10000000; i++) { s += o.a + o.f + o.k + o.l; }
  return s;
}
t0 = Date.now(); acc = run3();
console.log("getprop x4 (12-prop obj) 10M: " + (Date.now() - t0) + " ms acc=" + acc);
