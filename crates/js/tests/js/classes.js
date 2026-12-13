class Animal {
  static count = 0;
  #secret = 42;
  name;
  constructor(name) { this.name = name; Animal.count++; }
  speak() { return `${this.name} makes a sound`; }
  get secret() { return this.#secret; }
  set secret(v) { this.#secret = v; }
  static create(n) { return new this(n); }
  #priv() { return "private " + this.name; }
  callPriv() { return this.#priv(); }
  static { this.initialized = true; }
}
class Dog extends Animal {
  constructor(name, breed) { super(name); this.breed = breed; }
  speak() { return super.speak() + " (woof)"; }
  toString() { return `Dog(${this.name})`; }
}
const d = new Dog("Rex", "lab");
console.log(d.speak(), d.secret, d instanceof Dog, d instanceof Animal, Animal.count, String(d));
d.secret = 7; console.log(d.secret, d.callPriv(), Animal.initialized);
const a2 = Dog.create("Fido"); console.log(a2.speak(), a2.constructor.name, Animal.count);
try { Animal(); } catch (e) { console.log(e.constructor.name); }
class Temp { static #x = 1; static get x() { return Temp.#x; } static has(o) { return #x in o; } }
console.log(Temp.x, Temp.has(Temp), Temp.has({}));
class E2 extends Error { constructor(m) { super(m); this.name = "E2"; } }
try { throw new E2("boom"); } catch (e) { console.log(e.name, e.message, e instanceof E2, e instanceof Error, String(e)); }
class A { m() { return "A"; } } class B extends A { m() { const f = () => super.m(); return f() + "B"; } } console.log(new B().m());
const Anon = class { hi() { return "anon"; } }; console.log(new Anon().hi(), Anon.name);
class Acc { constructor() { this.items = []; } add(x) { this.items.push(x); return this; } } console.log(new Acc().add(1).add(2).items);
class Arr extends Array { sum() { return this.reduce((a, b) => a + b, 0); } }
const arr = new Arr(); arr.push(1, 2, 3); console.log(arr.sum(), arr.length, arr instanceof Array);
const obj = { __proto__: { inherited: 1 }, own: 2 }; console.log(obj.inherited, Object.keys(obj));
class Fields { a = 1; b = this.a + 1; ["c" + 1] = 3; static s = "st"; arrow = () => this.a; }
const f = new Fields(); console.log(f.a, f.b, f.c1, Fields.s, f.arrow.call(null));
