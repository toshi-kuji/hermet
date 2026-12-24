// The checks of scripts/security-model.cjs on definitions that are wrong on purpose: each must be refused, and a property
// without tests must be shown as not verified.
// Usage: node scripts/test-security-model.cjs
const { document, problems, verified } = require("./security-model.cjs");

const files = { "a.rs": "fn right() {}", "t.mjs": "the test" };
const read = (file) => files[file] ?? null;
const property = () => ({ id: "one-thing", title: "T", claim: "C", how: "H", assumes: [], yours: [], code: [{ path: "a.rs", has: "fn right" }], tests: [{ path: "t.mjs", has: "the test", what: "W" }], check: { in: ".", run: ["x"], broken: ["b"] }, unverified: ["U"] });
const model = (...properties) => ({ title: "T", summary: "S", intro: ["I"], protects: ["P"], inputs: ["I"], trusted: "T", boundaries: [], properties, not_covered: ["N"] });

let failed = 0;
const is = (what, ok, got) => { if (!ok) failed++; console.log(`${ok ? "OK  " : "NG  "} ${what}${ok ? "" : `: ${JSON.stringify(got)}`}`); };
const refused = (what, change, why) => {
  const wrong = model(property());
  change(wrong.properties[0], wrong);
  const got = problems(wrong, read);
  is(`refused: ${what}`, got.length === 1 && got[0].includes(why), got);
};

is("a right definition", problems(model(property()), read).length === 0, problems(model(property()), read));
refused("a file that is gone", (p) => (p.tests[0].path = "gone.mjs"), "there is no gone.mjs");
refused("a test that was renamed", (p) => (p.tests[0].has = "another test"), 't.mjs does not have "another test"');
refused("code that was renamed", (p) => (p.code[0].has = "fn left"), 'a.rs does not have "fn left"');
refused("a reference without the text to find", (p) => (p.code[0].has = ""), "has is missing");
refused("a check that nothing shows to fail", (p) => (p.check.broken = []), "nothing shows that it can fail");
refused("a check without a command", (p) => (p.check.run = []), "no command to run");
refused("a check without tests", (p) => (p.tests = []), "a check without the tests it runs");
refused("no test, and nothing said about it", (p) => { delete p.check; p.tests = []; p.unverified = []; }, "does not say what is not verified");
refused("a result written by hand", (p) => (p.status = "passed"), "status is not a field of the definition");
refused("no word on what is not verified", (p) => delete p.unverified, "unverified is missing");
refused("an id that is no name", (p) => (p.id = "One thing"), "lowercase words");
refused("one id twice", (_, m) => m.properties.push(property()), "two properties have this id");
refused("no list of what is not protected", (_, m) => delete m.not_covered, "not_covered is missing");

const none = { ...property(), tests: [], check: undefined };
is("a property without tests is not verified", verified(none) === "none" && document(model(none)).includes("| [T](#one-thing) | **Not verified** |"), document(model(none)));
const tests = { ...property(), check: undefined };
is("tests alone are not a repeatable check", verified(tests) === "tests" && document(model(tests)).includes("| [T](#one-thing) | Tests in CI |"), document(model(tests)));
console.log(failed ? `${failed} NG` : "all OK");
process.exitCode = failed ? 1 : 0;
