// The document of Hermet's security model, made from its one definition (security/model.json).
//
// The definition says what Hermet protects, where it is in the code, which tests are behind it, and what is not verified.
// What is made from it is not edited by hand: docs/security-model.md.
//
// This stops when the definition no longer matches the repository: a file it names is gone, a file does not have the text
// it is named for (a test was renamed or taken out), or a property says neither what tests it nor what is not verified.
// How a property is verified is worked out here from what the definition has. It cannot be written there, so a property
// without tests is always shown as not verified.
//
// Usage: node scripts/security-model.cjs            writes docs/security-model.md
//        node scripts/security-model.cjs --check    writes nothing, and fails when the document is not what would be written
const fs = require("fs");
const path = require("path");

const DEFINITION = "security/model.json", DOCUMENT = "docs/security-model.md";

const FIELDS = {
  model: { required: ["title", "summary", "intro", "protects", "inputs", "trusted", "boundaries", "properties", "not_covered"], optional: [] },
  property: { required: ["id", "title", "claim", "how", "assumes", "yours", "code", "tests", "unverified"], optional: ["limits", "check"] },
  code: { required: ["path", "has"], optional: [] },
  test: { required: ["path", "has", "what"], optional: [] },
  check: { required: ["in", "run", "broken"], optional: [] },
};

// How a property is verified, from what it has
const VERIFIED = {
  check: "Repeatable check, which is also run on Workers broken on purpose",
  tests: "Tests in CI",
  none: "**Not verified**",
};
const verified = (property) => (property.check ? "check" : property.tests.length ? "tests" : "none");

// What does not match, as text. `read` gives a file of the repository, or null when there is none
function problems(model, read) {
  const found = [];
  const fields = (kind, value, where) => {
    for (const name of FIELDS[kind].required) if (value[name] === undefined || value[name] === "") found.push(`${where}: ${name} is missing`);
    for (const name of Object.keys(value)) if (![...FIELDS[kind].required, ...FIELDS[kind].optional].includes(name)) found.push(`${where}: ${name} is not a field of the definition`);
  };
  const named = ({ path: file, has }, where) => {
    const text = file && read(file);
    if (file && text === null) found.push(`${where}: there is no ${file}`);
    else if (file && has && !text.includes(has)) found.push(`${where}: ${file} does not have ${JSON.stringify(has)}`);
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
    for (const test of property.tests) { fields("test", test, where); named(test, where); }
    if (property.check) {
      fields("check", property.check, `${where}, check`);
      if (!property.tests.length) found.push(`${where}: a check without the tests it runs`);
      if (!property.check.run?.length) found.push(`${where}, check: no command to run`);
      if (!property.check.broken?.length) found.push(`${where}, check: nothing shows that it can fail`);
    }
    if (verified(property) === "none" && !property.unverified.length) found.push(`${where}: no test, and it does not say what is not verified`);
  }
  return found;
}

const list = (items) => items.map((item) => `- ${item}\n`).join("");
const link = (file) => `[\`${file}\`](../${file})`;

function document(model) {
  const row = (p) => `| [${p.title}](#${p.id}) | ${VERIFIED[verified(p)]} |\n`;
  const property = (p) => {
    let out = `<a id="${p.id}"></a>\n### ${p.title}\n\n\`${p.id}\` · ${VERIFIED[verified(p)]}\n\n${p.claim}\n\n**How.** ${p.how}\n\n`;
    if (p.assumes.length) out += `**It holds when:**\n\n${list(p.assumes)}\n`;
    if (p.yours.length) out += `**Your responsibility:**\n\n${list(p.yours)}\n`;
    if (p.limits?.length) out += `**Known limits:**\n\n${list(p.limits)}\n`;
    out += `**In the code:** ${p.code.map((c) => link(c.path)).join(", ")}\n\n`;
    if (p.tests.length) out += `**Tests:**\n\n${list(p.tests.map((t) => `${link(t.path)}: ${t.what}.`))}\n`;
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

module.exports = { problems, document, verified };

if (require.main === module) {
  const root = path.join(__dirname, "..");
  const read = (file) => { try { return fs.readFileSync(path.join(root, file), "utf8").replaceAll("\r\n", "\n"); } catch { return null; } };
  const model = JSON.parse(read(DEFINITION));
  const found = problems(model, read);
  if (found.length) {
    console.error(found.map((problem) => `${DEFINITION}: ${problem}`).join("\n"));
    process.exit(1);
  }
  const made = document(model);
  if (!process.argv.includes("--check")) fs.writeFileSync(path.join(root, DOCUMENT), made);
  else if (read(DOCUMENT) !== made) {
    console.error(`${DOCUMENT} is not what ${DEFINITION} says. Run: node scripts/security-model.cjs`);
    process.exit(1);
  }
  console.log(`${model.properties.length} properties: ${["check", "tests", "none"].map((how) => `${model.properties.filter((p) => verified(p) === how).length} ${{ check: "with a repeatable check", tests: "with tests in CI", none: "not verified" }[how]}`).join(", ")}`);
}
