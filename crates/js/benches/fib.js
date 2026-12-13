var t0 = Date.now();
function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
var r = fib(30);
console.log("fib(30): " + (Date.now() - t0) + " ms r=" + r);
