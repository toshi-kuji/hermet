// The document of Hermet's security model, made from its one definition (security/model.json).
//
// The definition says what Hermet protects, where it is in the code, which tests are behind it, and what is not verified.
// What is made from it is not edited by hand: docs/security-model.md.
//
// This stops when the definition no longer matches the repository: a file it names is gone, a file does not have the lines
// it is named for (a test was renamed or taken out), or a property says neither what tests it nor what is not verified.
// The lines (`has`) are the checks themselves: the name of a test function, or the start of an assertion. A comment that
// describes them does not count, since it can stay when the check is gone.
// How a property is verified is worked out here, from the tests the definition names and from what CI runs
// (.github/workflows/ci.yml). It cannot be written there: a property without tests that CI runs is always shown as not
// verified, and a test that CI does not run is shown as one that is run by hand.
//
// Usage: node scripts/security-model.cjs            writes docs/security-model.md
//        node scripts/security-model.cjs --check    writes nothing, and fails when the document is not what would be written
const fs = require("fs");
const path = require("path");

const DEFINITION = "security/model.json", DOCUMENT = "docs/security-model.md", CI = ".github/workflows/ci.yml";

const FIELDS = {
  model: { required: ["title", "summary", "intro", "protects", "inputs", "trusted", "boundaries", "properties", "not_covered"], optional: [] },
  property: { required: ["id", "title", "claim", "how", "assumes", "yours", "code", "tests", "unverified"], optional: ["limits", "check"] },
  code: { required: ["path", "has"], optional: [] },
  // through: the file that runs the test, when the test is a module
  test: { required: ["path", "has", "what"], optional: ["through"] },
  check: { required: ["in", "run", "broken"], optional: [] },
};

// How a property is verified, from what it has
const VERIFIED = {
  check: "Repeatable check, which is also run on Workers broken on purpose",
  tests: "Tests in CI",
  none: "**Not verified**",
};
const verified = (property, read) => (!property.tests.some((test) => inCi(test, read)) ? "none" : property.check ? "check" : "tests");

// Whether CI runs a test: a Rust file through cargo test, and any other file where a step names it, by its path from the
// repository or from the step's folder. Comments and names of steps do not count, and neither do steps of manual runs alone
function inCi(test, read) {
  const file = test.through ?? test.path;
  const steps = (read(CI) ?? "").split(/\n      - /).map((step) => step.split("\n").filter((line) => !/^\s*(#|name:)/.test(line)).join("\n")).filter((step) => !/if: .*== 'workflow_dispatch'/.test(step));
  if (file.endsWith(".rs")) return steps.some((step) => /run: cargo test --locked(\n|$)/.test(step));
  const runs = (step, name) => step.split(/[\s"';&|()]+/).includes(name);
  return steps.some((step) => {
    const folder = /working-directory: (\S+)/.exec(step)?.[1];
    return folder ? file.startsWith(`${folder}/`) && runs(step, file.slice(folder.length + 1)) : runs(step, file);
  });
}

// The lines of a file that are not comments alone
const COMMENT = { ".py": /^#/, ".rs": /^(\/\/|\/\*|\*)/, ".cjs": /^(\/\/|\/\*|\*)/, ".mjs": /^(\/\/|\/\*|\*)/ };
const lines = (file, text) => { const comment = COMMENT[path.extname(file)]; return text.split("\n").filter((line) => !comment?.test(line.trim())); };

// What does not match, as text. `read` gives a file of the repository, or null when there is none
function problems(model, read) {
  const found = [];
  const fields = (kind, value, where) => {
    for (const name of FIELDS[kind].required) if (value[name] === undefined || value[name] === "") found.push(`${where}: ${name} is missing`);
    for (const name of Object.keys(value)) if (![...FIELDS[kind].required, ...FIELDS[kind].optional].includes(name)) found.push(`${where}: ${name} is not a field of the definition`);
  };
  const named = ({ path: file, has }, where) => {
    const text = file && read(file);
    if (!file) return;
    if (text === null) found.push(`${where}: there is no ${file}`);
    else if (!Array.isArray(has) || !has.length || has.some((line) => !line)) found.push(`${where}: ${file}: has names no line of the code`);
    else for (const line of has) if (!lines(file, text).some((of) => of.includes(line))) found.push(`${where}: ${file} does not have ${JSON.stringify(line)}${text.includes(line) ? " outside a comment" : ""}`);
  };
  fields("model", model, DEFINITION);
  if (found.length) return found;
  const ids = new Set();
  for (const property of model.properties) {
    const where = property.id || "a property without an id";
    const before = found.length;
    fields("property", property, where);
    if (found.length > before) continue;
    if (!/^[a-z]+(-[a-z]+)*$/.test(property.id)) found.push(`${where}: an id is lowercase words with - between them`);
    if (ids.has(property.id)) found.push(`${where}: two properties have this id`);
    ids.add(property.id);
    for (const code of property.code) { fields("code", code, where); named(code, where); }
    for (const test of property.tests) {
      fields("test", test, where);
      named(test, where);
      if (test.through && !read(test.through)?.includes(path.basename(test.path))) found.push(`${where}: ${test.through} does not run ${test.path}`);
    }
    if (property.check) {
      fields("check", property.check, `${where}, check`);
      if (!property.tests.some((test) => inCi(test, read))) found.push(`${where}: a check without a test that CI runs`);
      if (!property.check.run?.length) found.push(`${where}, check: no command to run`);
      if (!property.check.broken?.length) found.push(`${where}, check: nothing shows that it can fail`);
    }
    if (verified(property, read) === "none" && !property.unverified.length) found.push(`${where}: no test that CI runs, and it does not say what is not verified`);
  }
  return found;
}

const list = (items) => items.map((item) => `- ${item}\n`).join("");
const link = (file) => `[\`${file}\`](../${file})`;

function document(model, read) {
  const row = (p) => `| [${p.title}](#${p.id}) | ${VERIFIED[verified(p, read)]} |\n`;
  const property = (p) => {
    let out = `<a id="${p.id}"></a>\n### ${p.title}\n\n\`${p.id}\` · ${VERIFIED[verified(p, read)]}\n\n${p.claim}\n\n**How.** ${p.how}\n\n`;
    if (p.assumes.length) out += `**It holds when:**\n\n${list(p.assumes)}\n`;
    if (p.yours.length) out += `**Your responsibility:**\n\n${list(p.yours)}\n`;
    if (p.limits?.length) out += `**Known limits:**\n\n${list(p.limits)}\n`;
    out += `**In the code:** ${p.code.map((c) => link(c.path)).join(", ")}\n\n`;
    if (p.tests.length) out += `**Tests:**\n\n${list(p.tests.map((t) => `${link(t.path)}: ${t.what}.${inCi(t, read) ? "" : " CI does not run it: it is run by hand."}`))}\n`;
    if (p.check) out += `To run the check, in \`${p.check.in}\`:\n\n\`\`\`sh\n${p.check.run.join("\n")}\n\`\`\`\n\nThe same command runs it on Workers that are broken on purpose, and fails if the check does not notice:\n\n${list(p.check.broken)}\n`;
    if (p.unverified.length) out += `**Not verified:**\n\n${list(p.unverified)}\n`;
    return out;
  };
  return `<!-- Made from ${DEFINITION} by scripts/security-model.cjs. Change the definition and run: node scripts/security-model.cjs -->\n\n`
    + `# ${model.title}\n\n${model.summary}\n\n${model.intro.join("\n\n")}\n\n`
    + `To report a vulnerability, see [SECURITY.md](../SECURITY.md).\n\n`
    + `| Property | How it is verified |\n|---|---|\n${model.properties.map(row).join("")}\n`
    + `## What is protected\n\n${list(model.protects)}\n`
    + `## Who can supply input\n\n${list(model.inputs)}\n${model.trusted}\n\n`
    + `## Where trust changes\n\n| From | To | What passes |\n|---|---|---|\n${model.boundaries.map((b) => `| ${b.from} | ${b.to} | ${b.what} |\n`).join("")}\n`
    + `## Properties\n\n${model.properties.map(property).join("")}`
    + `## What Hermet does not protect\n\n${list(model.not_covered)}`;
}

module.exports = { problems, document, inCi, verified };

if (require.main === module) {
  const root = path.join(__dirname, "..");
  const read = (file) => { try { return fs.readFileSync(path.join(root, file), "utf8").replaceAll("\r\n", "\n"); } catch { return null; } };
  const model = JSON.parse(read(DEFINITION));
  const found = problems(model, read);
  if (found.length) {
    console.error(found.map((problem) => `${DEFINITION}: ${problem}`).join("\n"));
    process.exit(1);
  }
  const made = document(model, read);
  if (!process.argv.includes("--check")) fs.writeFileSync(path.join(root, DOCUMENT), made);
  else if (read(DOCUMENT) !== made) {
    console.error(`${DOCUMENT} is not what ${DEFINITION} says. Run: node scripts/security-model.cjs`);
    process.exit(1);
  }
  console.log(`${model.properties.length} properties: ${["check", "tests", "none"].map((how) => `${model.properties.filter((p) => verified(p, read) === how).length} ${{ check: "with a repeatable check", tests: "with tests in CI", none: "not verified" }[how]}`).join(", ")}`);
}
