// Typed arrays: every method, compared with node.
const show = (label, v) => console.log(label, Object.prototype.toString.call(v).slice(8, -1), v && v.constructor ? v.constructor.name : "-", Array.from(v).join(","));
const u = new Uint8Array([10, 9, 1, 200, 33]);
show("map", u.map((x, i) => x * 2 + i));
show("filter", u.filter((x) => x > 9));
show("sort", new Uint8Array(u).sort());
show("sort cmp", new Uint8Array(u).sort((a, b) => b - a));
show("sort f64", new Float64Array([3, -1, NaN, 0, -0, 2.5, -Infinity]).sort());
show("sort i16", new Int16Array([5, -300, 300, 0, -1]).sort());
show("toSorted", u.toSorted());
show("toReversed", u.toReversed());
show("with", u.with(1, 77));
show("copyWithin", new Uint8Array([1, 2, 3, 4, 5, 6]).copyWithin(0, 3));
show("copyWithin 2", new Uint8Array([1, 2, 3, 4, 5, 6]).copyWithin(2, 0, 3));
show("copyWithin neg", new Uint8Array([1, 2, 3, 4, 5, 6]).copyWithin(-2, 0));
show("slice", u.slice(1, -1));
show("slice neg", u.slice(-2));
show("subarray", u.subarray(1, 3));
show("reverse", new Uint8Array(u).reverse());
show("fill", new Uint16Array(4).fill(65537 + 5, 1, 3));
show("from", Uint32Array.from([1, 2, 3], (x) => x * 4294967295));
show("of", Int8Array.of(127, 128, 255, 256));
show("set", (() => { const t = new Uint8Array(6); t.set([1, 2], 1); t.set(new Uint8Array([9, 8]), 4); return t; })());
console.log("find", u.find((x) => x > 100), u.findIndex((x) => x > 100), u.findLast((x) => x < 10), u.findLastIndex((x) => x < 10));
console.log("search", u.indexOf(1), u.lastIndexOf(33), u.includes(200), u.includes(7), u.at(-1));
console.log("reduce", u.reduce((a, b) => a + b, 0), u.reduceRight((a, b) => a + "." + b), u.join("-"), u.some((x) => x === 1), u.every((x) => x > 1));
console.log("iter", [...u.keys()].join(), [...u.values()].join(), [...u.entries()].map((e) => e.join(":")).join());
console.log("map keeps kind", u.map((x) => x) instanceof Uint8Array, new Float32Array(2).map((x) => x + 0.5) instanceof Float32Array, new Int32Array(3).filter(() => true) instanceof Int32Array);
// views share a buffer
const buf = new ArrayBuffer(8);
const a8 = new Uint8Array(buf), a32 = new Uint32Array(buf), dv = new DataView(buf);
a32[0] = 0x01020304; a32[1] = 0xfffefdfc;
console.log("shared", a8.join(","), dv.getUint16(0), dv.getUint16(0, true), dv.getInt32(4, true), dv.getUint32(4));
const part = new Uint8Array(buf, 2, 4);
console.log("offset view", part.length, part.byteOffset, part.join(","), part.slice().buffer.byteLength, part.subarray(1).byteOffset);
// integer math the crypto libraries lean on
const big = 0xffffffff;
console.log("int ops", (big | 0), (big >>> 0), (big >> 3), (big >>> 28), (big << 4) >>> 0, Math.imul(0x12345678, 0x9abcdef0), Math.imul(-5, 0x7fffffff), (0x80000000 ^ 0x1) >>> 0, ~~3.99, -7 >> 1, -7 >>> 29);
console.log("float exact", 9007199254740991 + 2, Math.floor(123456789012.9 / 65536), (65535 * 65535 * 16 + 38 * 65535 * 65535) % 65536, 2 ** 53 - 1, 0.1 + 0.2);
const f = new Float64Array(16); f[0] = 65535; f[1] = 1e15; f[2] = -1.5;
let c = 1; for (let i = 0; i < 16; i++) { const v = f[i] + c + 65535; c = Math.floor(v / 65536); f[i] = v - c * 65536; }
console.log("carry", Array.from(f).join(","), c);
const u32 = new Uint32Array(4); u32[0] = -1; u32[1] = 4294967296 + 7; u32[2] = 1.9; u32[3] = -1.9;
const i32 = new Int32Array(2); i32[0] = 2147483648; i32[1] = 4294967295;
const u8c = new Uint8ClampedArray(4); u8c[0] = 300; u8c[1] = -4; u8c[2] = 1.5; u8c[3] = 2.5;
console.log("stores", u32.join(","), i32.join(","), u8c.join(","));
console.log("rotl", ((0x12345678 << 7) | (0x12345678 >>> 25)) >>> 0, (0xdeadbeef + 0xcafebabe) | 0, ((0xdeadbeef + 0xcafebabe) >>> 0).toString(16));
