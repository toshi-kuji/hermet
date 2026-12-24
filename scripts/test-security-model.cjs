// The checks of scripts/security-model.cjs on definitions that are wrong on purpose: each must be refused, and a property
// without tests must be shown as not verified.
// Usage: node scripts/test-security-model.cjs
const { document, inCi, problems, verified } = require("./security-model.cjs");

const ci = `jobs:
  test:
    steps:
      - name: The test (tests/named.mjs)
        # node tests/described.mjs
        run: node t.mjs && python3 t.py
      - run: cargo test --locked
      - name: In a folder
        working-directory: examples/a
        run: node tests/x.mjs
      - name: By hand
        if: github.event_name == 'workflow_dispatch'
        run: node manual.mjs
`;
const files = { ".github/workflows/ci.yml": ci, "a.rs": "fn right() {}\n/// fn described\n", "t.mjs": "// about the test\nis(\"the test\", 1, 1);", "t.py": "# about the test\ncheck(1)" };
const read = (file) => files[file] ?? null;
const property = () => ({ id: "one-thing", title: "T", claim: "C", how: "H", assumes: [], yours: [], code: [{ path: "a.rs", has: ["fn right"] }], tests: [{ path: "t.mjs", has: ['is("the test"'], what: "W" }], check: { in: ".", run: ["x"], broken: ["b"] }, unverified: ["U"] });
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
refused("a file that is gone", (p) => (p.code[0].path = "gone.rs"), "there is no gone.rs");
refused("a test that was renamed", (p) => (p.tests[0].has = ["another test"]), 't.mjs does not have "another test"');
refused("code that was renamed", (p) => (p.code[0].has = ["fn left"]), 'a.rs does not have "fn left"');
refused("one of two tests that is gone", (p) => p.tests[0].has.push("another test"), 't.mjs does not have "another test"');
refused("a test that only a comment tells of", (p) => (p.tests[0].has = ["about the test"]), "outside a comment");
refused("the same in Python", (p) => Object.assign(p.tests[0], { path: "t.py", has: ["about the test"] }), "outside a comment");
refused("code that only a comment tells of", (p) => (p.code[0].has = ["fn described"]), "outside a comment");
refused("a reference without a line to find", (p) => (p.code[0].has = []), "has names no line");
refused("a reference to an empty line", (p) => (p.tests[0].has = [""]), "has names no line");
refused("a check that nothing shows to fail", (p) => (p.check.broken = []), "nothing shows that it can fail");
refused("a check without a command", (p) => (p.check.run = []), "no command to run");
refused("a check without tests", (p) => (p.tests = []), "a check without a test that CI runs");
refused("no test, and nothing said about it", (p) => { delete p.check; p.tests = []; p.unverified = []; }, "does not say what is not verified");
refused("a result written by hand", (p) => (p.status = "passed"), "status is not a field of the definition");
refused("no word on what is not verified", (p) => delete p.unverified, "unverified is missing");
refused("an id that is no name", (p) => (p.id = "One thing"), "lowercase words");
refused("one id twice", (_, m) => m.properties.push(property()), "two properties have this id");
refused("no list of what is not protected", (_, m) => delete m.not_covered, "not_covered is missing");

refused("a module that the file named for it does not run", (p) => (p.tests[0].through = "a.rs"), "a.rs does not run t.mjs");

const ran = (file, through) => inCi({ path: file, through }, read);
is("what CI runs", ran("t.mjs") && ran("t.py") && ran("crates/a.rs") && ran("examples/a/tests/x.mjs") && ran("module.mjs", "t.mjs"), files);
for (const file of ["tests/x.mjs", "examples/b/tests/x.mjs", "tests/named.mjs", "tests/described.mjs", "manual.mjs", "module.mjs"]) is(`what CI does not run: ${file}`, !ran(file), file);
const byHand = property();
delete byHand.check;
byHand.tests[0].path = "manual.mjs";
is("a test that CI does not run is no proof", verified(byHand, read) === "none" && document(model(byHand), read).includes("W. CI does not run it: it is run by hand."), document(model(byHand), read));
const none = { ...property(), tests: [], check: undefined };
is("a property without tests is not verified", verified(none, read) === "none" && document(model(none), read).includes("| [T](#one-thing) | **Not verified** |"), document(model(none), read));
const tests = { ...property(), check: undefined };
is("tests alone are not a repeatable check", verified(tests, read) === "tests" && document(model(tests), read).includes("| [T](#one-thing) | Tests in CI |"), document(model(tests), read));
console.log(failed ? `${failed} NG` : "all OK");
process.exitCode = failed ? 1 : 0;
