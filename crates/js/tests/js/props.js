// Property lists: order, flags, accessors, big objects (hashed index), big index keys.

// order: integer keys ascending first, then strings in insertion order, then symbols
var s1 = Symbol('s1');
var o = { b: 1, 2: 'two', a: 2, [s1]: 3, 1: 'one' };
o[4294967294] = 'max index';
o[134217728] = 'past 2^27';
o[134217727] = 'just under 2^27';
o['4294967295'] = 'not an index';
o.z = 26;
console.log(Object.keys(o).join(','));
console.log(Reflect.ownKeys(o).length, String(Reflect.ownKeys(o)[Reflect.ownKeys(o).length - 1]));
console.log(o[134217728], o['134217728'], o[4294967294], o[4294967295], o[134217727]);
delete o[134217728];
console.log(Object.keys(o).join(','), 134217728 in o, 134217727 in o);
o[134217728] = 'back';
console.log(o[134217728], Object.keys(o).indexOf('134217728'));

// flags
var d = {};
Object.defineProperty(d, 'ro', { value: 1, writable: false, enumerable: true, configurable: false });
Object.defineProperty(d, 'hidden', { value: 2, writable: true, enumerable: false, configurable: true });
d.ro = 5;
d.hidden = 7;
console.log(d.ro, d.hidden, Object.keys(d).join(','), JSON.stringify(Object.getOwnPropertyDescriptor(d, 'ro')));
console.log(JSON.stringify(Object.getOwnPropertyDescriptor(d, 'hidden')), delete d.ro, delete d.hidden, Object.getOwnPropertyNames(d).join(','));
Object.defineProperty(d, 'x', { value: 1, writable: true, enumerable: true, configurable: true });
Object.defineProperty(d, 'x', { enumerable: false });
console.log(JSON.stringify(Object.getOwnPropertyDescriptor(d, 'x')));

// accessors
var count = 0;
var acc = {
  get v() { return 'got' + (++count); },
  set v(x) { this._v = x * 2; },
};
acc.v = 21;
console.log(acc.v, acc.v, acc._v, typeof Object.getOwnPropertyDescriptor(acc, 'v').get, typeof Object.getOwnPropertyDescriptor(acc, 'v').set);
var onlyGet = {};
Object.defineProperty(onlyGet, 'g', { get: function () { return 9; }, configurable: true });
onlyGet.g = 4;
console.log(onlyGet.g, Object.getOwnPropertyDescriptor(onlyGet, 'g').set, JSON.stringify(Object.keys(onlyGet)));
Object.defineProperty(onlyGet, 'g', { value: 'data now' });
console.log(onlyGet.g, JSON.stringify(Object.getOwnPropertyDescriptor(onlyGet, 'g')));
class K {
  get name() { return 'k'; }
  static get tag() { return 'static'; }
}
console.log(new K().name, K.tag, Object.getOwnPropertyNames(K.prototype).join(','));

// freeze / seal
var f = { a: 1, get b() { return 2; } };
Object.freeze(f);
f.a = 9;
f.c = 1;
console.log(f.a, f.c, Object.isFrozen(f), Object.isSealed(f), JSON.stringify(Object.getOwnPropertyDescriptor(f, 'a')));
var se = { a: 1 };
Object.seal(se);
se.a = 2;
delete se.a;
console.log(se.a, Object.isSealed(se), Object.isFrozen(se));

// a big object: past the hashed index threshold, lookups, deletes, re-adds, order
var big = {};
for (var i = 0; i < 100; i++) big['k' + i] = i;
var sum = 0;
for (var i = 0; i < 100; i++) sum += big['k' + i];
console.log(sum, Object.keys(big).length, big.k0, big.k99, big.k50, 'k100' in big);
for (var i = 0; i < 100; i += 3) delete big['k' + i];
console.log(Object.keys(big).length, big.k0, big.k1, big.k3, big.k98, Object.keys(big).slice(0, 5).join(','));
for (var i = 0; i < 100; i += 3) big['k' + i] = -i;
console.log(Object.keys(big).length, big.k0, big.k3, big.k99, Object.keys(big).slice(-3).join(','));
var mixed = {};
for (var i = 0; i < 40; i++) mixed[i % 2 ? 'p' + i : i * 1000] = i;
console.log(Object.keys(mixed).slice(0, 4).join(','), Object.keys(mixed).slice(-2).join(','), mixed[38000], mixed.p39);

// growing one by one, then shrinking to nothing
var g = {};
for (var i = 0; i < 40; i++) g['x' + i] = i;
for (var i = 0; i < 40; i++) delete g['x' + i];
console.log(Object.keys(g).length, JSON.stringify(g));
g.again = 1;
console.log(JSON.stringify(g));

// symbols as keys in a big object
var syms = [];
var so = {};
for (var i = 0; i < 40; i++) {
  var sy = Symbol('s' + i);
  syms.push(sy);
  so[sy] = i;
}
var ss = 0;
for (var i = 0; i < 40; i++) ss += so[syms[i]];
console.log(ss, Object.getOwnPropertySymbols(so).length, String(Object.getOwnPropertySymbols(so)[39]));

// functions: name / length / prototype, bound functions
function named(a, b, c) {}
var bound = named.bind(null, 1);
console.log(named.name, named.length, typeof named.prototype, named.prototype.constructor === named, bound.name, bound.length);
console.log(Object.getOwnPropertyNames(named).filter(function (n) { return n != 'arguments' && n != 'caller'; }).sort().join(','), new bound(2) instanceof named);

// iterators (records keep the iterator object)
var it = { from: 1, to: 4, [Symbol.iterator]() { var c = this.from, t = this.to; return { next: function () { return c <= t ? { value: c++, done: false } : { value: undefined, done: true }; } }; } };
console.log([...it].join(','), Array.from(it).length);
var [p, q, ...rest] = it;
console.log(p, q, rest.join('|'));
function* gen() { yield 1; yield* [2, 3]; return 4; }
console.log([...gen()].join(','));

// JSON round trip of nested objects
var j = JSON.parse('{"id":"1234567890","n":5,"list":[{"a":1},{"a":2,"b":[3,4]}],"1234567890":"by id","nested":{"deep":{"x":null}}}');
console.log(JSON.stringify(j), Object.keys(j).join(','));
