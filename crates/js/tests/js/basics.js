var a = 1, b = 2;
console.log(a + b, a - b, a * b, a / b, 7 % 3, 2 ** 10, -7 % 3);
console.log("x" + 1, 1 + "2", "3" * "4", true + 1, null + 1, undefined + 1);
console.log(1 == "1", 1 === "1", null == undefined, null === undefined, NaN == NaN);
console.log(typeof 1, typeof "s", typeof {}, typeof [], typeof null, typeof undefined, typeof function(){}, typeof Symbol());
console.log(0.1 + 0.2, 1e21, 1e-7, 123456789012, -0, 1/3, 100, 2.5e-3, 5e-324);
console.log((255).toString(16), (255).toString(2), (0.5).toString(2), (3.14159).toFixed(2), (1234.5678).toFixed(1));
console.log(parseInt("42px"), parseInt("0x1f"), parseFloat("3.14abc"), Number("  12  "), Number(""), Number("abc"));
console.log(5 & 3, 5 | 3, 5 ^ 3, ~5, 1 << 31, -1 >>> 0, -16 >> 2);
let s = "Hello";
s += ", world";
console.log(s, s.length, s.toUpperCase(), s.indexOf("o"), s.slice(-5), s.split(", "));
const obj = { x: 1, y: [1, 2, 3], "z-w": true, nested: { k: "v" } };
console.log(obj.x, obj.y[2], obj["z-w"], obj.nested.k, JSON.stringify(obj));
for (let i = 0; i < 3; i++) { console.log("loop", i); }
let i = 10; while (i > 7) { i--; } console.log(i);
do { i++; } while (i < 12); console.log(i);
outer: for (var x = 0; x < 3; x++) { for (var y = 0; y < 3; y++) { if (y == 1) continue outer; if (x == 2) break outer; console.log(x, y); } }
switch (3) { case 1: console.log("one"); case 3: console.log("three"); case 4: console.log("four"); break; default: console.log("def"); }
switch ("z") { case "a": console.log("a"); break; default: console.log("default"); case "b": console.log("b fallthrough"); }
console.log([1, 2, 3].map(x => x * 2), [1, 2, 3, 4].filter(x => x % 2), [1, 2, 3].reduce((a, b) => a + b, 0));
console.log(void 0, !0, !!"", [] + [], [] + {}, [1,2] + [3]);
console.log(String([1, [2, [3]]]), String(null), String(123n === undefined));
