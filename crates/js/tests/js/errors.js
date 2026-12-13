try { null.x; } catch (e) { console.log(e.constructor.name, e.message); }
try { undefinedVar; } catch (e) { console.log(e.name, e.message); }
try { (void 0)(); } catch (e) { console.log(e.name); }
try { const c = 1; c = 2; } catch (e) { console.log(e.name, e.message); }
try { throw { custom: true }; } catch ({ custom }) { console.log("custom", custom); }
function f() { try { return "try"; } finally { console.log("finally runs"); } } console.log(f());
function g() { for (const x of [1, 2, 3]) { try { if (x == 2) return x; } finally { console.log("fin", x); } } } console.log(g());
function h() { try { throw 1; } catch (e) { return "caught " + e; } finally { console.log("h finally"); } } console.log(h());
let log = []; for (let i = 0; i < 3; i++) { try { if (i == 1) continue; log.push(i); } finally { log.push("f" + i); } } console.log(log);
try { try { throw new Error("inner"); } finally { console.log("inner finally"); } } catch (e) { console.log("outer caught", e.message); }
const err = new RangeError("r", { cause: "why" }); console.log(err.cause, err instanceof RangeError, err.toString());
try { JSON.parse("{bad"); } catch (e) { console.log(e.name); }
try { new Array(-1); } catch (e) { console.log(e.name); }
try { ({}).x.y; } catch (e) { console.log(e.message); }
try { let o = {}; o.f(); } catch (e) { console.log(e.message.includes("is not a function")); }
console.log(typeof new Error().stack);
label: { console.log("in block"); break label; console.log("never"); } console.log("after block");
