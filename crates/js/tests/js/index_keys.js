// integer-like keys in literals, patterns and classes (webpack chunk maps: {8925: fn})
var d = { 8925: 1, "77": 3, x: 4, 0: 5, 1.5: 6, "007": 7, 4294967295: 8 };
console.log(d[8925], d["8925"], d[77], d[0], d["1.5"], d["007"], d[4294967295]);
console.log(Object.keys(d).join(","));
var ks = []; for (var o in d) ks.push(o); console.log(ks.join(","));
console.log(d.hasOwnProperty(8925), Object.prototype.hasOwnProperty.call(d, "77"), "0" in d, JSON.stringify(d));
var m = { 12() { return "m12"; }, get 3() { return "g3"; }, 44: function () {}, 45: () => 1 };
console.log(m[12](), m[3], m[44].name, m[45].name, Object.keys(m).join(","));
var { 0: a, 2: c, ...rest } = ["x", "y", "z", "w"];
console.log(a, c, JSON.stringify(rest));
class K { 5() { return "k5"; } static 7() { return "s7"; } 9 = "f9"; }
console.log(new K()[5](), K[7](), new K()[9], Object.getOwnPropertyNames(K.prototype).join(","));
var mods = {}; var chunk = { 3348: function (m) { m.exports = 42; }, 593: function () {} };
for (var id in chunk) if (Object.prototype.hasOwnProperty.call(chunk, id)) mods[id] = chunk[id];
var mod = { exports: {} }; mods[3348].call(mod.exports, mod); console.log(mod.exports, Object.keys(mods).join(","));
console.log(JSON.stringify(Object.entries({ 2: "b", 1: "a", z: "c" })), Object.assign({}, { 10: 1 })[10]);
