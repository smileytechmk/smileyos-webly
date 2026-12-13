var t0 = Date.now();
var parts = [];
for (var i = 0; i < 300000; i++) { parts.push("item" + i + ":" + (i * 7 % 13)); }
var joined = parts.join(",");
var cnt = 0;
var sp = joined.split(",");
for (var j = 0; j < sp.length; j++) { if (sp[j].indexOf("9") >= 0) cnt++; }
var m = {};
for (var k = 0; k < 300000; k++) { m["k" + (k % 5000)] = (m["k" + (k % 5000)] || 0) + 1; }
console.log("strings 300k: " + (Date.now() - t0) + " ms cnt=" + cnt + " len=" + joined.length);
