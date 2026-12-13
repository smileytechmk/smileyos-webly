// Long strings: += in a loop (append buffers shared by prefixes) and indexed reads of a long
// non-ASCII string (position index) - must equal node and finish in well under a second.
let t0 = Date.now();
let s = "";
for (let i = 0; i < 200000; i++) s += "ab" + (i % 10);
console.log("append ascii", s.length, s.slice(0, 9), s.slice(-6));
let u = "";
for (let i = 0; i < 100000; i++) u += "ж" + (i % 7) + "é";
let sum = 0;
for (let i = 0; i < u.length; i += 997) sum += u.charCodeAt(i);
console.log("append non-ascii", u.length, u.charCodeAt(0), u.charCodeAt(u.length - 1), sum);
let k = 0;
for (let i = 0; i < u.length; i++) k = (k * 31 + u.charCodeAt(i)) | 0;
console.log("scan non-ascii", k, u.indexOf("ж6é", 50000), u.slice(1234, 1240), u.substring(99990, 100005));
const p = u; const q = u + "X"; const r = u + "Y";
console.log("aliases", p.length, q.length, r.length, q[q.length - 1], r[r.length - 1], p === u, q.endsWith("X"), r.endsWith("Y"), q.startsWith(p));
const parts = []; let a = "x".repeat(300);
for (let i = 0; i < 5; i++) { a = a + i; parts.push(a); }
console.log("prefixes", parts.map((x) => x.length + ":" + x.slice(-3)).join(" "));
// a surrogate pair that straddles an index boundary (every 32 units): the unit AT the
// boundary and the ones around it must read right
let sp = "a".repeat(31) + "😀" + "b".repeat(200) + "é";
let codes = [];
for (const i of [30, 31, 32, 33, 34, 63, 64, 65, 95, 96, 97, sp.length - 1]) codes.push(sp.charCodeAt(i));
console.log("straddle", sp.length, codes.join(","), sp.indexOf("b", 20), sp.slice(31, 34), sp.codePointAt(31));
let sp2 = "";
for (let i = 0; i < 300; i++) sp2 += (i % 31 === 30) ? "😀" : "x";
let c2 = 0;
for (let i = 0; i < sp2.length; i++) c2 = (c2 * 33 + sp2.charCodeAt(i)) | 0;
console.log("straddle2", sp2.length, c2, sp2.indexOf("😀", 100), sp2.lastIndexOf("x"));
