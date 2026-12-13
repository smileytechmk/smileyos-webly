console.log("start");
const p = new Promise((res) => res(1));
p.then(v => { console.log("then", v); return v + 1; }).then(v => console.log("then2", v));
Promise.resolve().then(() => console.log("micro1"));
queueMicrotask(() => console.log("micro2"));
async function f() { console.log("f start"); const v = await p; console.log("after await", v); return v * 10; }
f().then(r => console.log("f result", r));
async function thrower() { await null; throw new Error("async boom"); }
thrower().catch(e => console.log("caught", e.message));
Promise.all([1, Promise.resolve(2), new Promise(r => r(3))]).then(v => console.log("all", v));
Promise.allSettled([Promise.reject(new Error("x")), 5]).then(v => console.log("settled", v.map(x => x.status)));
Promise.race([new Promise(() => {}), Promise.resolve("race")]).then(v => console.log("race", v));
Promise.any([Promise.reject(1), Promise.resolve("any")]).then(v => console.log("any", v));
(async () => { try { await Promise.reject(new TypeError("tt")); } catch (e) { console.log("try/await", e.name); } finally { console.log("finally"); } })();
Promise.reject(new Error("fin")).finally(() => console.log("finally cb")).catch(e => console.log("after finally", e.message));
async function* agen() { yield 1; await null; yield 2; }
(async () => { const out = []; for await (const x of agen()) out.push(x); console.log("for await", out); })();
const thenable = { then(res) { res("thenable!"); } };
(async () => console.log("await thenable", await thenable))();
console.log("end");
