var t0 = Date.now();
var a = [];
for (var i = 0; i < 1000000; i++) a.push(i * 2);
var s = 0;
for (var r = 0; r < 5; r++) for (var j = 0; j < a.length; j++) s += a[j];
var b = a.map(function (x) { return x + 1; }).filter(function (x) { return x % 3 == 0; });
var o = b.reduce(function (p, c) { return p + c; }, 0);
console.log("arrays 1M: " + (Date.now() - t0) + " ms s=" + s + " o=" + o);
