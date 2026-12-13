// Joined steps (bytecode::fuse): every run of steps the VM joins, on its fast and slow paths,
// with throws in the middle and jumps into the middle of a run.
function show(label, f, typeOnly) {
  try {
    console.log(label, f());
  } catch (e) {
    console.log(label, "threw", e.constructor.name, typeOnly ? "" : e.message);
  }
}

// SetLocal + Pop (+ Jump), GetArg + SetLocal + Pop, GetLocal + Inc / Dec + SetLocal + Pop
show("put", function () {
  var a = 1, b = 2, s = "";
  for (var i = 0; i < 5; i++) {
    a = a + b;
    if (i & 1) continue;
    s = s + i;
  }
  var j = 10;
  while (j > 0) { j--; }
  return [a, s, i, j];
});
show("args", function () {
  function f(x, y, z) { var r = [x, y, z]; x = 9; return r.concat([x, arguments.length]); }
  return f(1).concat(f(1, 2, 3, 4));
});
show("inc bigint", function () { var n = 5n; n++; n++; n--; return String(n); });
show("inc string", function () { var n = "41"; n++; return n; });
show("inc object", function () { var n = { valueOf: function () { return 7; } }; n++; return n; });
show("inc throws", function () { var n = { valueOf: function () { throw new Error("no number"); } }; n++; return n; });
show("inc symbol", function () { var n = Symbol("s"); n--; return n; });
show("dec undefined", function () { var n; n--; return n; });

// GetLocal + GetLocal, GetLocal + GetProp, This + GetProp, Dup + GetProp
show("props", function () {
  var o = { a: 1, b: { c: 2 } }, p = o;
  return [o.a, p.b.c, o.missing, "abc".length];
});
show("prop of undefined", function () { var o; return o.x; });
show("prop of null", function () { var o = null; return o.x; });
show("getter throws", function () {
  var o = { get x() { throw new RangeError("from getter"); } };
  return o.x;
});
show("this prop", function () {
  function P() { this.v = 3; }
  P.prototype.get = function () { return this.v + this.w; };
  var p = new P();
  p.w = 4;
  return p.get();
});
show("this prop strict undefined", function () {
  "use strict";
  function g() { return this.x; }
  return g();
});
show("method on undefined", function () { var o = {}; return o.nope.call(1); });
// (the message names the callee differently from V8)
show("method missing", function () { var o = {}; return o.nope(); }, true);

// SetProp + Pop, SetEnv + Pop
show("set", function () {
  var o = {}, n = 0;
  o.a = 1;
  o.b = o.a + 1;
  function bump() { n = n + 1; }
  bump(); bump();
  return [o.a, o.b, n];
});
show("setter throws", function () {
  var o = { set x(v) { throw new TypeError("setter says no " + v); } };
  o.x = 5;
  return "unreached";
});
show("set on frozen strict", function () {
  "use strict";
  var o = Object.freeze({ a: 1 });
  o.a = 2;
  return o.a;
}, true);
show("set on undefined", function () { var o; o.x = 1; return o; });

// StrictEq / StrictNe / Lt / Le / Gt / Ge + JumpIfFalse
show("compare", function () {
  var r = [], vals = [0, -0, 1, NaN, "1", null, undefined, 2n];
  for (var i = 0; i < vals.length; i++) {
    for (var j = 0; j < vals.length; j++) {
      var a = vals[i], b = vals[j], m = 0;
      if (a === b) m |= 1;
      if (a !== b) m |= 2;
      if (a < b) m |= 4;
      if (a <= b) m |= 8;
      if (a > b) m |= 16;
      if (a >= b) m |= 32;
      r.push(m);
    }
  }
  return r.join(",");
});
show("compare objects", function () {
  var order = [];
  var a = { valueOf: function () { order.push("a"); return 1; } };
  var b = { valueOf: function () { order.push("b"); return 2; } };
  var r = [];
  if (a < b) r.push("lt");
  if (b >= a) r.push("ge");
  if (a > b) r.push("gt");
  return r.concat(order).join(" ");
});
show("compare throws", function () {
  var a = { valueOf: function () { throw new Error("no compare"); } };
  if (a < 1) return "lt";
  return "not lt";
});
show("compare strings", function () { var a = "apple", b = "banana"; if (a < b) return "lt"; return "ge"; });

// Null + StrictNe / StrictEq + JumpIfFalse
show("null checks", function () {
  var r = [], vals = [null, undefined, 0, "", false, {}];
  for (var i = 0; i < vals.length; i++) {
    var v = vals[i], m = 0;
    if (v !== null) m |= 1;
    if (v === null) m |= 2;
    r.push(m);
  }
  return r.join(",");
});

// Undef + Return
show("return undefined", function () {
  function f() {}
  function g(x) { if (x) return; return 1; }
  return [f(), g(1), g(0)];
});
show("derived constructor without super", function () {
  class A {}
  class B extends A { constructor() { } }
  return new B();
});
show("constructor returns", function () {
  function C() { this.a = 1; }
  return new C().a;
});

// a jump into the middle of a joined run: the plain steps behind it still run
show("labels", function () {
  var out = [];
  outer: for (var i = 0; i < 3; i++) {
    for (var j = 0; j < 3; j++) {
      if (j === 1) continue outer;
      if (i === 2) break outer;
      out.push(i + ":" + j);
    }
  }
  var k = 0, s = 0;
  do { s = s + k; k++; } while (k < 4);
  return out.join(" ") + " " + s;
});
show("switch", function () {
  var r = [];
  for (var i = 0; i < 5; i++) {
    switch (i) {
      case 0: r.push("zero"); break;
      case 1:
      case 2: r.push("small"); continue;
      default: r.push("big");
    }
    r.push("|");
  }
  return r.join("");
});
show("try in loop", function () {
  var n = 0, caught = 0;
  for (var i = 0; i < 4; i++) {
    try {
      if (i % 2) throw new Error("odd");
      n = n + i;
    } catch (e) {
      caught++;
    } finally {
      n = n + 100;
    }
  }
  return [n, caught];
});
show("generator", function () {
  function* g(a) { var x = a; x++; var y = yield x; y = y + x; yield y; return x; }
  var it = g(1), r = [];
  r.push(it.next().value);
  r.push(it.next(10).value);
  r.push(it.next().value);
  return r;
});
show("closure env", function () {
  var fs = [];
  for (let i = 0; i < 3; i++) { let k = i * 2; fs.push(function () { k = k + 1; return k; }); }
  return fs.map(function (f) { return f() + f(); });
});
