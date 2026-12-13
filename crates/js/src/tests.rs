

#[test]
fn object_table_growth_asks_the_host() {
    fn low(need: usize) -> bool {
        need > 4 * 1024 * 1024
    }
    let mut vm = crate::vm::Vm::new();
    vm.mem_low = Some(low);
    vm.budget = u64::MAX;
    let r = vm.eval_script("var a = []; for (;;) a.push({});", "loop.js");
    let e = r.err().expect("the loop must be stopped");
    let msg = alloc::string::String::from(vm.to_js_string(&e).unwrap().as_str());
    assert!(msg.contains("Out of memory"), "{}", msg);
    assert!(vm.oom);
}

#[test]
fn stopped_script_leaves_a_trace() {
    fn low(need: usize) -> bool {
        need > 4 * 1024 * 1024
    }
    let mut vm = crate::vm::Vm::new();
    vm.mem_low = Some(low);
    vm.budget = u64::MAX;
    let _ = vm.eval_script("function fill() { var a = []; for (;;) a.push({}); }\nfill();", "loop.js");
    let t = vm.stop_trace.take().expect("trace");
    assert!(t.starts_with("Out of memory"), "{}", t);
    assert!(t.contains("at fill (loop.js:1"), "{}", t);
}

#[test]
fn bigint_basics() {
    let mut vm = crate::Vm::new();
    vm.budget = u64::MAX;
    let src = r#"
        var out = [];
        out.push(typeof 10n, String(2n ** 64n), (0xffn << 4n).toString(16), (-7n / 2n).toString(), (-7n % 2n).toString());
        out.push(BigInt("12345678901234567890") * 3n + "", BigInt(2 ** 53) + 1n + "", BigInt.asUintN(64, -1n) + "", BigInt.asIntN(8, 255n) + "");
        out.push(1n == 1, 2n > 1, 1n < 1.5, 10n === 10n, [1n].includes(1n), -(-5n) + "", (~5n) + "", (5n & -2n) + "");
        var x = 1n; x++; out.push(x + "", Number(12n), 0n ? "t" : "f", `${123n}`);
        try { 1n + 1; out.push("nothrow"); } catch (e) { out.push(e instanceof TypeError); }
        try { JSON.stringify({a: 1n}); } catch (e) { out.push(e instanceof TypeError); }
        out.push(Object.prototype.toString.call(1n), new Map([[1n, "a"]]).get(1n));
        out.join(",");
    "#;
    let v = match vm.eval_script_opts(src, "t.js", true) {
        Ok(v) => v,
        Err(e) => panic!("{}", vm.to_string_lossy(&e)),
    };
    let s = vm.to_string_lossy(&v);
    assert_eq!(s, "bigint,18446744073709551616,ff0,-3,-1,37037036703703703670,9007199254740993,18446744073709551615,-1,true,true,true,true,true,5,-6,4,2,12,f,123,true,true,[object BigInt],a");
}

#[test]
fn full_object_table_stops_the_next_task_too() {
    // apps.apple.com: the table refused to grow, the script was stopped, but the next
    // task allocated unguarded until the table doubled and the kernel panicked.
    fn low(need: usize) -> bool {
        need > 0
    }
    let mut vm = crate::vm::Vm::new();
    vm.mem_low = Some(low);
    vm.begin_task(u64::MAX);
    let r = vm.eval_script("var a = []; for (;;) a.push({});", "a.js");
    assert!(r.is_err());
    let cap = vm.objs.capacity();
    vm.begin_task(u64::MAX);
    let r = vm.eval_script("var b = []; for (var i = 0; i < 100000; i++) b.push({});", "b.js");
    let e = r.err().expect("the second task must be stopped too");
    let msg = alloc::string::String::from(vm.to_js_string(&e).unwrap().as_str());
    assert!(msg.contains("Out of memory"), "{}", msg);
    assert_eq!(vm.objs.capacity(), cap, "no growth past the refusal");
}

#[test]
fn object_table_chunks() {
    use crate::objtable::{ObjTable, CHUNK};
    let mut t = ObjTable::new();
    for i in 0..(CHUNK * 3 + 5) {
        let id = t.push(None).ok().unwrap();
        assert_eq!(id as usize, i);
    }
    assert_eq!(t.len(), CHUNK * 3 + 5);
    assert_eq!(t.capacity(), CHUNK * 4);
    assert!(t.get(CHUNK * 3 + 5).is_none());
    assert!(t[CHUNK * 2 + 1].is_none());
    assert_eq!(t.iter_mut().count(), CHUNK * 3 + 5);
}

#[test]
fn emotion_hash_intrinsic_matches_js() {
    // the minified @emotion/hash as BBC ships it (detected -> native) and the same code with
    // the multiplier written differently (not detected -> interpreted): same results
    let f = r#"function(e){for(var t,n=0,r=0,o=e.length;o>=4;++r,o-=4)t=1540483477*(65535&(t=255&e.charCodeAt(r)|(255&e.charCodeAt(++r))<<8|(255&e.charCodeAt(++r))<<16|(255&e.charCodeAt(++r))<<24))+(59797*(t>>>16)<<16),n=1540483477*(65535&(t^=t>>>24))+(59797*(t>>>16)<<16)^1540483477*(65535&n)+(59797*(n>>>16)<<16);switch(o){case 3:n^=(255&e.charCodeAt(r+2))<<16;case 2:n^=(255&e.charCodeAt(r+1))<<8;case 1:n=1540483477*(65535&(n^=255&e.charCodeAt(r)))+(59797*(n>>>16)<<16)}return(((n=1540483477*(65535&(n^=n>>>13))+(59797*(n>>>16)<<16))^n>>>15)>>>0).toString(36)}"#;
    let slow = f.replace("1540483477", "(1540483476+1)");
    let src = alloc::format!(
        "var fast = {}; var slow = {}; var out = []; var words = ['', 'a', 'ab', 'abc', 'abcd', 'abcde', 'display:flex;color:red;', 'Ìre Àrd ћирилица 😀 x', '@media (min-width: 37.5rem){{.x{{column-count:3;}}}}'];\
         for (var i = 0; i < 300; i++) words.push(words[i % 9] + i + words[(i * 7) % 9]);\
         var bad = 0; for (var w of words) if (fast(w) !== slow(w)) {{ bad++; out.push(w + ' ' + fast(w) + ' ' + slow(w)); }}\
         out.unshift(bad); out.join('|')",
        f, slow
    );
    let mut vm = crate::Vm::new();
    vm.budget = u64::MAX;
    let r = match vm.eval_script_opts(&src, "emotion.js", true) {
        Ok(v) => v,
        Err(e) => panic!("{}", vm.to_string_lossy(&e)),
    };
    let s = vm.to_string_lossy(&r);
    assert_eq!(s, "0", "{}", s);
    assert!(vm.intrinsic_calls >= 309, "intrinsic used {} times", vm.intrinsic_calls);
}

#[test]
fn styled_components_intrinsics_match_js() {
    // phash and flatten as bbc.com ships them (detected -> native) and the same code written so
    // it is not detected (interpreted): same results
    let hash = "function(e,t){for(var r=t.length;r;)e=33*e^t.charCodeAt(--r);return e}";
    let hash_slow = hash.replace("33*e", "(32+1)*e");
    let helpers = r#"var Z=Object.freeze([]);var e8=function(e){return null==e||!1===e||""===e};function eA(e){return"function"==typeof e}function eE(e){return"object"==typeof e&&"styledComponentId"in e}function eR(e){return null!==e&&"object"==typeof e&&e.constructor.name===Object.name&&!("props"in e&&e.$$typeof)}var e6=function(){function e(e){this.name=e}e.prototype.inject=function(e,t){injected++};e.prototype.getName=function(e){return this.name+"-kf"};return e}();var te=function(e){var t=[];for(var r in e){var o=e[r];e.hasOwnProperty(r)&&!e8(o)&&(eA(o)?t.push(r+":",o,";"):t.push(r+": "+o+";"))}return t};var injected=0;"#;
    let flat = r#"function tt(e,t,r,n){if(e8(e))return[];if(eE(e))return[".".concat(e.styledComponentId)];if(eA(e))return!eA(e)||e.prototype&&e.prototype.isReactComponent||!t?[e]:tt(e(t),t,r,n);return e instanceof e6?r?(e.inject(r,n),[e.getName(n)]):[e]:eR(e)?te(e):Array.isArray(e)?Array.prototype.concat.apply(Z,e.map(function(e){return tt(e,t,r,n)})):[e.toString()]}"#;
    // `return []` hides a marker; `ts` calls itself, so all of it is interpreted
    let flat_slow = flat.replace("return[]", "return []").replace("tt(", "ts(");
    use crate::intrinsic::{detect, SC_FLATTEN, SC_HASH};
    let d = |s: &str, n: u16| detect(s, (0, s.len() as u32), n);
    assert_eq!(d(hash, 2), SC_HASH);
    assert_eq!(d("function phash(h, x) { for (var i = x.length; i;) h = h * 33 ^ x.charCodeAt(--i); return h; }", 2), SC_HASH);
    assert_eq!(d("(e,t)=>{for(let r=t.length;r;)e=33*e^t.charCodeAt(--r);return e}", 2), SC_HASH);
    assert_eq!(d(&hash_slow, 2), 0);
    assert_eq!(d("function(e,t){for(var r=t.length;r;)e=31*e^t.charCodeAt(--r);return e}", 2), 0);
    assert_eq!(d("function(e,t){for(var r=t.length;r;)e=33*e^t.charCodeAt(--r);return t}", 2), 0);
    assert_eq!(d("function(e,t){for(var r=t.length;r;)e=33*e^t.charCodeAt(--r);return e;e++}", 2), 0);
    assert_eq!(d(flat, 4), SC_FLATTEN);
    assert_eq!(d(&flat_slow, 4), 0);
    // styled-components v5 returns strings, not arrays: not this intrinsic
    assert_eq!(d(r#"function Ne(e,n,t,r){if(Array.isArray(e)){for(var o,s=[],i=0,a=e.length;i<a;i+=1)""!==(o=Ne(e[i],n,t,r))&&(Array.isArray(o)?s.push.apply(s,o):s.push(o));return s}if(Ee(e))return"";if(b(e))return"."+e.styledComponentId;if(E(e)){if("function"!=typeof(l=e)||l.prototype&&l.prototype.isReactComponent||!n)return e;var c=e(n);return Ne(c,n,t,r)}var l;return e instanceof ve?t?(e.inject(t,r),e.getName(r)):e:S(e)?_e(e):e.toString()}"#, 4), 0);
    let src = alloc::format!(
        r#"{helpers} var hfast = {hash}; var hslow = {hash_slow}; {flat} {flat_slow}
        var out = [], bad = 0;
        var words = ['', 'a', 'ab', 'display:flex;color:red;', 'Ìre Àrd ћирилица 😀 x', '@media (min-width: 37.5rem){{.x{{column-count:3;}}}}'];
        for (var i = 0; i < 60; i++) words.push(words[i % 6] + i + words[(i * 7) % 6]);
        var seeds = [5381, 0, -0, -1, 2147483647, -2147483648, 4294967295, 0.5, -7.25, 1e20, NaN];
        for (var w of words) for (var h of seeds) {{
            var a = hfast(h, w), b = hslow(h, w);
            if (!Object.is(a, b)) {{ bad++; out.push(h + ' ' + w + ' ' + a + ' ' + b); }}
        }}
        if (!Object.is(hfast(5381, 123), hslow(5381, 123)) || hfast('5381', 'ab') !== hslow('5381', 'ab')) {{ bad++; out.push('odd args'); }}
        function ser(a) {{ return Array.isArray(a) ? '[' + a.map(ser).join(',') + ']' + (a.isCss ? 'css' : '') : typeof a === 'function' ? 'fn' : typeof a === 'string' ? JSON.stringify(a) : String(a); }}
        var fn1 = function(p) {{ return p.color; }}, fn2 = function(p) {{ return ['b:', p.size, 'px;', fn1]; }};
        var ctx = {{ color: 'red', size: 12 }}, sheet = {{}};
        var css1 = Object.assign(['a:', fn1, ';'], {{ isCss: true }});
        var holes = [1, , 2];
        var cases = ['', 'x', 'color:red;', 0, 1.5, -0, NaN, 1e21, true, false, null, undefined, [], ['a', 'b'],
            [['a', ['b', ['']]], 'c', null, false, 0, true, undefined], css1, [css1, 'x', [fn1, fn2]], new e6('fade'),
            {{ styledComponentId: 'sc-1' }}, {{ a: 1, b: 'x', c: null, d: fn1 }}, holes, Object.assign(['q', 'r'], {{ isCss: true }}),
            Object.assign(['q'], {{ other: 1 }}), [Symbol.iterator], fn1, fn2, [[[[['deep']]]]], [new String('boxed')]];
        for (var c of cases) for (var args of [[], [ctx], [ctx, sheet, 'stylis']]) {{
            var a = ser(tt(c, args[0], args[1], args[2])), b = ser(ts(c, args[0], args[1], args[2]));
            if (a !== b) {{ bad++; out.push(ser(c) + ' ' + a + ' ' + b); }}
        }}
        out.unshift(bad + ' injected ' + injected); out.join('|')"#
    );
    let mut vm = crate::Vm::new();
    vm.budget = u64::MAX;
    let r = match vm.eval_script_opts(&src, "styled.js", true) {
        Ok(v) => v,
        Err(e) => panic!("{}", vm.to_string_lossy(&e)),
    };
    let s = vm.to_string_lossy(&r);
    // keyframes with a style sheet are injected once by each version
    assert_eq!(s, "0 injected 2", "{}", s);
    // hashes: 66 words x 11 seeds; flatten: the plain cases and the arrays inside the others
    assert!(vm.intrinsic_calls >= 726 + 40, "intrinsic used {} times", vm.intrinsic_calls);
}

#[test]
fn styled_components_join_interleave_match_js() {
    // joinStringArray and interleave as bbc.com ships them (native) against the same code
    // written so it is not recognised (interpreted)
    let join = r#"function e$(e,t){if(0===e.length)return"";for(var r=e[0],n=1;n<e.length;n++)r+=t?t+e[n]:e[n];return r}"#;
    let join_slow = join.replace("e$(", "jslow(").replace("n++", "n+=1");
    let inter = "function tc(e,t){for(var r=[e[0]],n=0,o=t.length;n<o;n+=1)r.push(t[n],e[n+1]);return r}";
    let inter_slow = inter.replace("tc(", "tslow(").replace("n+=1", "n++");
    use crate::intrinsic::{detect, SC_INTERLEAVE, SC_JOIN};
    let d = |s: &str| detect(s, (0, s.len() as u32), 2);
    assert_eq!(d(join), SC_JOIN);
    assert_eq!(d(&join_slow), 0);
    assert_eq!(d(inter), SC_INTERLEAVE);
    assert_eq!(d(&inter_slow), 0);
    assert_eq!(d("(e,t)=>{for(let r=[e[0]],n=0,o=t.length;n<o;n+=1)r.push(t[n],e[n+1]);return r}"), SC_INTERLEAVE);
    assert_eq!(d("function j(a,s){if(0===a.length)return'';for(var r=a[0],i=1;i<a.length;i++)r+=s?s+a[i]:a[i];return r;}"), SC_JOIN);
    // a different body is not taken for it
    assert_eq!(d(r#"function e$(e,t){if(0===e.length)return"";for(var r=e[0],n=1;n<e.length;n++)r+=t?e[n]+t:e[n];return r}"#), 0);
    let src = alloc::format!(
        r#"{join} {join_slow} {inter} {inter_slow}
        function show(v) {{ return Array.isArray(v) ? '[' + v.map(show).join(',') + ']' : typeof v + ':' + String(v); }}
        var bad = [], f = function() {{}};
        var lists = [[], ['a'], ['a', 'b', 'c'], [''], ['x', ''], ['x', 1], [1], [null, 'a'], [, 'a'], ['a', , 'b'], ['é', 'ж', '😀'],
            Object.assign(['p', 'q'], {{ isCss: true }}), [['nested'], 'x'], [undefined], [true, 'x']];
        var seps = [undefined, '', ',', ' - ', 0, 1, null, false, NaN, 'ж'];
        for (var l of lists) for (var s of seps) {{
            var a = show(e$(l, s)), b = show(jslow(l, s));
            if (a !== b) bad.push('join ' + show(l) + ' sep ' + String(s) + ': ' + a + ' / ' + b);
        }}
        function tag(s) {{ return s; }}
        var strs = [[], ['only'], ['a', 'b'], ['a', 'b', 'c'], tag`x${{1}}y${{2}}z`, tag`plain`, [, 'h'], Object.freeze(['f', 'g'])];
        var vals = [[], [1], [1, 2], [f, 'x', null], [, 3], ['a', 'b', 'c', 'd']];
        for (var e of strs) for (var t of vals) {{
            var a = show(tc(e, t)), b = show(tslow(e, t));
            if (a !== b) bad.push('interleave ' + show(e) + ' ' + show(t) + ': ' + a + ' / ' + b);
        }}
        bad.length + (bad.length ? ' ' + bad.join(' | ') : '')"#
    );
    let mut vm = crate::Vm::new();
    vm.budget = u64::MAX;
    let r = match vm.eval_script_opts(&src, "styled2.js", true) {
        Ok(v) => v,
        Err(e) => panic!("{}", vm.to_string_lossy(&e)),
    };
    let s = vm.to_string_lossy(&r);
    assert_eq!(s, "0", "{}", s);
    // joins of plain string lists + every interleave of plain arrays went native
    assert!(vm.intrinsic_calls >= 60, "intrinsic used {} times", vm.intrinsic_calls);
}

#[test]
fn nacl_field_multiply_runs_natively() {
    // tests/js/nacl.js (compared with node by tests/run.sh) must go through the intrinsic:
    // without it one X25519 key agreement is ~12 million interpreter steps
    let src = include_str!("../tests/js/nacl.js");
    let mut vm = crate::Vm::new();
    vm.budget = u64::MAX;
    if let Err(e) = vm.eval_script_opts(src, "nacl.js", true) {
        panic!("{}", vm.to_string_lossy(&e));
    }
    assert!(vm.intrinsic_calls > 10_000, "intrinsic used {} times", vm.intrinsic_calls);
    // limbs that are not small whole numbers still give what the JavaScript gives
    let a: [f64; 16] = core::array::from_fn(|i| (i as f64) * 4099.0 - 30000.0);
    let b: [f64; 16] = core::array::from_fn(|i| 65535.0 - (i as f64) * 17.0);
    let r = crate::intrinsic::nacl_gf_mul(&a, &b);
    assert!(r.iter().all(|x| *x == libm::floor(*x) && *x >= -65536.0 && *x < 131072.0), "{:?}", r);
}

#[test]
fn error_stack_is_built_when_read() {
    let mut vm = crate::Vm::new();
    vm.budget = u64::MAX;
    let src = r#"
        var out = [];
        function make() { return new Error("boom"); }
        var e = make();
        out.push(Object.getOwnPropertyNames(e).sort().join("+"), e.hasOwnProperty("stack"), Object.keys(e).length);
        var d = Object.getOwnPropertyDescriptor(make(), "stack");
        out.push(typeof d.value, d.writable, d.enumerable, d.configurable);
        out.push(e.stack.split("\n")[0], e.stack.split("\n")[1].trim(), e.stack === e.stack);
        var changed = make(); changed.message = "later"; out.push(changed.stack.split("\n")[0]);
        var set = make(); set.stack = "mine"; out.push(set.stack, set.propertyIsEnumerable("stack"));
        var gone = make(); delete gone.stack; out.push(gone.stack);
        var frozen = make(); Object.freeze(frozen); frozen.stack = "no"; out.push(frozen.stack.split("\n")[0]);
        var sealed = make(); Object.seal(sealed); sealed.stack = "yes"; out.push(sealed.stack);
        var child = Object.create(make()); out.push(typeof child.stack);
        try { null.x; } catch (t) { out.push(t.stack.split("\n")[0]); }
        out.join("|");
    "#;
    let v = match vm.eval_script_opts(src, "t.js", true) {
        Ok(v) => v,
        Err(e) => panic!("{}", vm.to_string_lossy(&e)),
    };
    let s = vm.to_string_lossy(&v);
    assert_eq!(
        s,
        "message+stack|true|0|string|true|false|true|Error: boom|at make (t.js:3:27)|true|Error: boom|mine|false||Error: boom|yes|string|TypeError: Cannot read properties of null (reading 'x')"
    );
}

#[test]
fn stack_position_in_one_long_line() {
    let mut vm = crate::Vm::new();
    vm.budget = u64::MAX;
    let mut src = alloc::string::String::new();
    for i in 0..40_000 {
        src.push_str(&alloc::format!("var v{}={};", i, i));
    }
    let at = src.len();
    src.push_str("function far(){return new Error('far')};far().stack");
    let v = match vm.eval_script_opts(&src, "long.js", true) {
        Ok(v) => v,
        Err(e) => panic!("{}", vm.to_string_lossy(&e)),
    };
    let s = vm.to_string_lossy(&v);
    assert!(s.contains(&alloc::format!("at far (long.js:1:{})", at + 16)), "{}", s);
}

#[test]
fn deleted_map_entries_are_dropped_by_gc() {
    let mut vm = crate::Vm::new();
    vm.budget = u64::MAX;
    let src = r#"
        var free = new Map(), held = new Map();
        free.set("keep", 0); held.set("keep", 0);
        for (var i = 0; i < 500; i++) { free.set("k" + i, i); held.set("k" + i, i); }
        for (var i = 0; i < 495; i++) { free.delete("k" + i); held.delete("k" + i); }
        var walker = held.keys(); walker.next();
        0;
    "#;
    if let Err(e) = vm.eval_script_opts(src, "t.js", true) {
        panic!("{}", vm.to_string_lossy(&e));
    }
    let slots = |vm: &mut crate::Vm, name: &str| -> usize {
        let k = vm.key_str(name);
        let g = vm.global;
        match vm.get(g, k) {
            Ok(crate::Value::Object(o)) => match &vm.obj(o).kind {
                crate::object::ObjKind::Map(d) => d.keys.len(),
                _ => 0,
            },
            _ => 0,
        }
    };
    assert_eq!((slots(&mut vm, "free"), slots(&mut vm, "held")), (501, 501));
    vm.gc();
    assert_eq!((slots(&mut vm, "free"), slots(&mut vm, "held")), (6, 501));
    let check = r#"
        var rest = []; for (var r = walker.next(); !r.done; r = walker.next()) rest.push(r.value);
        free.set("new", 1); free.delete("k496");
        [free.size, [...free.keys()].join("+"), free.get("k499"), free.has("k0"), rest.join("+"), held.size].join("|");
    "#;
    let v = match vm.eval_script_opts(check, "t2.js", true) {
        Ok(v) => v,
        Err(e) => panic!("{}", vm.to_string_lossy(&e)),
    };
    assert_eq!(vm.to_string_lossy(&v), "6|keep+k495+k497+k498+k499+new|499|false|k495+k496+k497+k498+k499|6");
    vm.gc();
    assert_eq!(slots(&mut vm, "held"), 6);
}

#[test]
fn calls_reuse_frames_and_arguments() {
    let mut vm = crate::Vm::new();
    vm.budget = u64::MAX;
    let src = r#"
        var out = [];
        function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
        out.push(fib(20));
        function rest(a, ...more) { return a + ":" + more.join(","); }
        function args() { return arguments.length + "/" + Array.prototype.join.call(arguments, ","); }
        out.push(rest(1), rest(1, 2, 3), args(), args(4, 5, 6, 7));
        function thrower(d) { if (d === 0) throw new RangeError("deep"); return thrower(d - 1) + 1; }
        for (var i = 0; i < 3; i++) { try { thrower(50); } catch (e) { out.push(e.message + i); } }
        function* gen(a, b) { yield a; yield b; return a + b; }
        var g = gen(3, 4); out.push(g.next().value, fib(10), g.next().value, g.next().value);
        class Base { constructor(x) { this.x = x; } get twice() { return this.x * 2; } }
        class Kid extends Base { constructor(x, y) { super(x); this.y = y; } sum() { return [this.x, this.y].map((v) => v + 1).reduce((p, c) => p + c, 0); } }
        out.push(new Kid(5, 6).sum(), new Kid(1, 2).twice);
        var bound = rest.bind(null, "b"); out.push(bound(9, 8), Math.max.apply(null, [3, 9, 4]), [3, 1, 2].sort((p, q) => p - q).join(""));
        var keep = []; function hold() { keep.push(arguments); return arguments; } hold(1, 2); hold(3); fib(12); out.push(keep[0][1], keep[1][0], keep[0].length);
        out.join("|");
    "#;
    let v = match vm.eval_script_opts(src, "t.js", true) {
        Ok(v) => v,
        Err(e) => panic!("{}", vm.to_string_lossy(&e)),
    };
    assert_eq!(vm.to_string_lossy(&v), "6765|1:|1:2,3|0/|4/4,5,6,7|deep0|deep1|deep2|3|55|4|7|13|2|b:9,8|9|123|2|3|2");
}

/// Property lists against a plain reference list: random inserts, overwrites, flag changes,
/// removes and lookups of every key kind (atoms, indexes, indexes past 2^27, symbols),
/// growing past the hashed-index size and shrinking below it again.
#[test]
fn prop_map_matches_a_reference_list() {
    use crate::object::{Prop, PropKey, PropMap, PropVal};
    use crate::value::{Atom, SymId, Value};
    use alloc::vec::Vec;
    let mut seed: u32 = 0x1234_5678;
    let mut rnd = move |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % n
    };
    for round in 0..400u32 {
        let mut m = PropMap::new();
        let mut r: Vec<(PropKey, f64, u8)> = Vec::new();
        let spread = [8u32, 40, 200, 3000][(round % 4) as usize];
        let steps = 50 + rnd(1500);
        for step in 0..steps {
            let id = rnd(spread);
            let k = match rnd(6) {
                0 | 1 | 2 => PropKey::Atom(Atom(id)),
                3 => PropKey::Index(id),
                4 => PropKey::Index((1 << 27) + id * 7919),
                _ => PropKey::Sym(SymId(id)),
            };
            match rnd(10) {
                0..=4 => {
                    let v = (round * 100000 + step) as f64;
                    let f = rnd(8) as u8;
                    m.insert(k, Prop::data(Value::Number(v), f));
                    match r.iter_mut().find(|e| e.0 == k) {
                        Some(e) => {
                            e.1 = v;
                            e.2 = f;
                        }
                        None => r.push((k, v, f)),
                    }
                }
                5 | 6 => {
                    let got = m.remove(&k).map(|p| match p.val {
                        PropVal::Data(Value::Number(n)) => (n, p.flags),
                        _ => panic!("bad value"),
                    });
                    let want = r.iter().position(|e| e.0 == k).map(|i| {
                        let e = r.remove(i);
                        (e.1, e.2)
                    });
                    assert_eq!(got, want, "remove round {} step {}", round, step);
                }
                7 => {
                    let f = rnd(8) as u8;
                    if let Some(mut p) = m.get_mut(&k) {
                        p.set_flags(f);
                    }
                    if let Some(e) = r.iter_mut().find(|e| e.0 == k) {
                        e.2 = f;
                    }
                }
                _ => {}
            }
            // every key the reference has is found with its value and flags, and a few
            // that it does not have are not found
            assert_eq!(m.len(), r.len(), "len round {} step {}", round, step);
            if step % 7 == 0 || r.len() < 40 {
                for e in r.iter() {
                    let p = m.get(&e.0).unwrap_or_else(|| panic!("lost {:?} round {} step {}", e.0, round, step));
                    match p.val {
                        PropVal::Data(Value::Number(n)) => assert_eq!(*n, e.1),
                        _ => panic!("bad value"),
                    }
                    assert_eq!(p.flags, e.2);
                }
                let keys: Vec<PropKey> = m.keys().collect();
                let want: Vec<PropKey> = r.iter().map(|e| e.0).collect();
                assert_eq!(keys, want, "order round {} step {}", round, step);
            }
            let probe = PropKey::Atom(Atom(spread + rnd(100)));
            assert!(m.get(&probe).is_none());
        }
        let c = m.clone();
        let keys: Vec<PropKey> = c.keys().collect();
        let want: Vec<PropKey> = r.iter().map(|e| e.0).collect();
        assert_eq!(keys, want);
        for e in r.iter() {
            assert!(c.get(&e.0).is_some());
        }
    }
}

/// Strings: building, joining, cutting, comparing and hashing against Rust strings.
#[test]
fn strings_match_rust_strings() {
    use crate::value::JsStr;
    use alloc::string::String;
    use core::hash::{Hash, Hasher};
    let words = ["", "a", "hello", "Здраво", "ë ç", "😀x", "long text with spaces and more words to make it longer"];
    let h = |s: &dyn Fn(&mut crate::util::FxHasher)| {
        let mut x = crate::util::FxHasher::default();
        s(&mut x);
        x.finish()
    };
    for a in words.iter() {
        for b in words.iter() {
            let ja = JsStr::new(a);
            let jb = JsStr::from_string(String::from(*b));
            let j = JsStr::concat(&ja, &jb);
            let mut s = String::from(*a);
            s.push_str(b);
            assert_eq!(j.as_str(), s);
            assert_eq!(j.len(), s.encode_utf16().count());
            assert_eq!(j.is_ascii(), s.is_ascii());
            assert_eq!(j.is_empty(), s.is_empty());
            assert_eq!(j == JsStr::new(&s), true);
            assert_eq!(h(&|x| j.hash(x)), h(&|x| s.as_str().hash(x)));
            let u: alloc::vec::Vec<u16> = s.encode_utf16().collect();
            for i in 0..=u.len() {
                for k in i..=u.len() {
                    let sub = j.substring(i, k);
                    assert_eq!(sub.to_utf16(), String::from_utf16_lossy(&u[i..k]).encode_utf16().collect::<alloc::vec::Vec<u16>>());
                }
                if i < u.len() {
                    assert_eq!(j.code_unit(i), Some(u[i]));
                }
            }
            assert_eq!(ja.cmp(&jb), a.encode_utf16().cmp(b.encode_utf16()));
            let copies: alloc::vec::Vec<JsStr> = (0..5).map(|_| j.clone()).collect();
            drop(copies);
            assert_eq!(j.as_str(), s);
        }
    }
}
