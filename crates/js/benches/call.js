function run() {
  function add(a, b) { return a + b; }
  var r = 0;
  for (var i = 0; i < 10000000; i++) { r = add(r, 1); }
  return r;
}
var t0 = Date.now(); var r = run();
console.log("call(fn) 10M: " + (Date.now() - t0) + " ms r=" + r);
function run2() {
  var c = 0;
  var f = function (d) { c += d; return c; };
  var r = 0;
  for (var i = 0; i < 10000000; i++) { r = f(1); }
  return r;
}
t0 = Date.now(); r = run2();
console.log("closure call(fn) 10M: " + (Date.now() - t0) + " ms r=" + r);
function run3() {
  var a = [];
  for (var i = 0; i < 1000000; i++) a.push(i * 2);
  var s = 0;
  for (var r = 0; r < 10; r++) for (var j = 0; j < a.length; j++) s += a[j];
  return s;
}
t0 = Date.now(); r = run3();
console.log("array index 10M: " + (Date.now() - t0) + " ms r=" + r);
function run4() {
  var s = "";
  var n = 0;
  for (var i = 0; i < 2000000; i++) { var t = "a" + i; n += t.length + t.charCodeAt(0); }
  return n;
}
t0 = Date.now(); r = run4();
console.log("string concat+charCodeAt 2M: " + (Date.now() - t0) + " ms r=" + r);
