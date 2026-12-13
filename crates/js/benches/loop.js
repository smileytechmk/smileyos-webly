function run() {
  var s = 0;
  for (var i = 0; i < 20000000; i++) { s = (s + i) | 0; }
  return s;
}
var t0 = Date.now(); var s = run();
console.log("loop_int(fn) 20M: " + (Date.now() - t0) + " ms  s=" + s);
function run2() {
  let s = 0;
  for (let i = 0; i < 20000000; i++) { s = (s + i) | 0; }
  return s;
}
t0 = Date.now(); s = run2();
console.log("loop_int(let) 20M: " + (Date.now() - t0) + " ms  s=" + s);
function run3() {
  var s = 0.5;
  for (var i = 0; i < 20000000; i++) { s = s * 1.0000001 + 0.25; }
  return s;
}
t0 = Date.now(); s = run3();
console.log("loop_float 20M: " + (Date.now() - t0) + " ms  s=" + s);
