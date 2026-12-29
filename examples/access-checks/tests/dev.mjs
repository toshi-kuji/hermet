// Cloudflare Access on hermet dev: no one is let in until a person is named, and nothing of the stand-in is in what a
// deploy uploads. (examples/access-checks; workerd alone, nothing reaches Cloudflare)
//   1. hermet dev as it is: every page and API at cloudflare_access answers 403, whatever the browser sends
//   2. hermet dev --access-email: every request is that person's, checked by the Worker as it checks a real token
//   3. The person's ID is the same in every run, and another address has another
//   4. The Worker hermet dev runs is the built one, byte for byte; the build has nothing of the stand-in; no key is in a
//      file; and hermet build and hermet deploy do not take the option
//
// Usage (in examples/access-checks, with hermet on PATH, after hermet build): node tests/dev.mjs
import { spawn, spawnSync } from "node:child_process";
import { readdirSync, readFileSync, rmSync } from "node:fs";
import { join, relative } from "node:path";
import { ask, done, is, pair, parts, root, sign, wait } from "./worker.mjs";

const PORT = 8805, base = `http://127.0.0.1:${PORT}`;
const CLERK = "clerk@example.com", OWNER = "owner@example.com";

const files = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((f) => (f.isDirectory() ? files(join(dir, f.name)) : [join(dir, f.name)])).sort();
const contents = (dir) => new Map(files(dir).map((f) => [relative(dir, f), readFileSync(f)]));
const same = (a, b) => a.size === b.size && [...a].every(([name, bytes]) => b.get(name)?.equals(bytes));

// hermet dev on the build in place, stopped with SIGTERM (it tells workerd to stop)
async function dev(...options) {
  if (await fetch(base).then(() => true, () => false)) throw new Error(`port ${PORT} already answers: stop what serves it first`);
  const child = spawn("hermet", ["dev", "--no-build", "--port", String(PORT), ...options], { cwd: root, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  child.stdout.on("data", (d) => (log += d));
  child.stderr.on("data", (d) => (log += d));
  // The lines about the site come after "Ready", in one go
  for (let i = 0; i < 300 && !/^Ready/m.test(log); i++) {
    if (child.exitCode !== null) throw new Error("hermet dev exited:\n" + log.slice(-3000));
    await wait(200);
  }
  await wait(300);
  return {
    log: () => log,
    async stop() {
      const gone = new Promise((r) => child.on("exit", r));
      child.kill("SIGTERM");
      await gone;
    },
  };
}

rmSync(join(root, ".hermet", "dev"), { recursive: true, force: true });
const built = contents(join(root, "build"));
const get = (path, headers) => ask(base, path, null, { headers });
const post = (path, body, headers) => ask(base, path, null, { body: JSON.stringify(body), headers });
const note = (path, headers) => ask(base, path, null, { body: new URLSearchParams({ note: "a" }), headers });
const login = async (user) => ({ cookie: (await post("/member/login", user)).headers.get("set-cookie")?.split(";")[0] });
// A token signed with a key that is not the stand-in's, in the header Access writes
const forged = { "cf-access-jwt-assertion": await sign(await pair(), "a", { email: OWNER }) };

// 1. No one is let in
let d = await dev();
try {
  for (const path of ["/staff", "/staff/me.json", "/owners/me.json", "/elsewhere/me.json", "/staff/editors"]) is(`no one: GET ${path}`, (await get(path)).status, 403);
  is("no one: POST /staff/price", (await post("/staff/price", 7)).status, 403);
  is("no one: the form at /staff/note", (await note("/staff/note")).status, 403);
  is("no one: a token the browser sends", [(await get("/staff", forged)).status, (await get("/staff/me.json", forged)).status], [403, 403]);
  is("the pages for everyone answer", (await get("/")).status, 200);
  const editor = await login("u-1");
  is("a member of the site is one there", (await get("/member/editor.json", editor)).text, '"u-1"');
  is("and is no one of Access", [(await get("/staff", editor)).status, (await get("/staff/me.json", editor)).status, (await note("/staff/editors/note", editor)).status], [403, 403, 403]);
  is("hermet dev says so", d.log().includes("Cloudflare Access: no one is let in"), true);
  const config = readFileSync(join(root, ".hermet", "dev", "default", "config.capnp"), "utf8");
  is("no stand-in runs", ["access.js", "globalOutbound", '"ACCESS"'].filter((word) => config.includes(word)), []);
} finally {
  await d.stop();
}

// 2. The person named
let clerk;
d = await dev("--access-email", CLERK);
try {
  const me = await get("/staff/me.json");
  clerk = me.status === 200 ? JSON.parse(me.text) : [];
  is("the person of a GET API", [me.status, clerk[1], /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(clerk[0])], [200, CLERK, true]);
  is("the person of a POST API", (await post("/staff/price", 7)).text, JSON.stringify([...clerk, 7]));
  is("a second application of the team", (await get("/owners/me.json")).text, JSON.stringify(clerk));
  is("an application of another team", (await get("/elsewhere/me.json")).status, 403);
  is("hermet dev says which", /as clerk@example\.com, for the applications of the team bookstore .*another team \(elsewhere\) answer 403/.test(d.log()), true);
  is("a token the browser sends is not read", (await get("/staff/me.json", forged)).text, JSON.stringify(clerk));
  const pages = [await get("/staff"), await get("/staff")];
  is("the page, twice", pages.map((p) => [p.status, p.text.includes("For the staff"), p.text.includes(CLERK)]), [[200, true, false], [200, true, false]]);
  is("the person has no session of the site", [(await get("/member/me.json")).status, (await get("/member/editor.json")).status, (await get("/staff/editors")).status], [401, 401, 401]);
  const [one, two] = [await login("u-1"), await login("u-2")];
  const both = await get("/staff/editors", one);
  is("a page that asks for both, and its Server Islands", [both.status, parts(both.text).said], [200, [clerk.join(" "), clerk.join(" ")]]);
  is("a form that asks for both", [(await note("/staff/editors/note")).status, (await note("/staff/editors/note", one)).headers.get("location")], [401, `/noted?who=${clerk[0]}&note=a`]);
  is("each API reads its own", [(await get("/staff/me.json", one)).text, (await get("/member/me.json", one)).text], [JSON.stringify(clerk), '"u-1"']);
  const desk = "/staff/limited-desk";
  const visits = [];
  for (const who of [{}, one, two, {}]) visits.push(await get(desk, who));
  is("a cached page counts once per visit before starting its islands", visits.map((v) => v.status), [200, 200, 200, 429]);
  is("no island output on refusal", visits[3].text, "Too Many Requests");
  const dynamic = [];
  for (const [id, method] of [["a", "GET"], ["a", "HEAD"], ["b", "GET"], ["c", "GET"]]) {
    dynamic.push((await fetch(base + "/limited-page/" + id, { method })).status);
  }
  is("HEAD and GET share one count across path values", dynamic, [200, 200, 200, 429]);
  const counted = [];
  for (const who of [{}, one, two, {}, one]) counted.push((await get("/staff/limited.json", who)).status);
  is("a limit per client counts the person of Access, whatever session is beside it", counted, [200, 200, 200, 429, 429]);
  counted.length = 0;
  for (const who of [{}, one, two, {}, one]) counted.push((await note("/staff/limited", who)).status);
  is("and so does a form's", counted, [303, 303, 303, 429, 429]);
} finally {
  await d.stop();
}

// 3. The ID, over runs
for (const [email, known] of [[OWNER, false], [CLERK, true]]) {
  d = await dev("--access-email", email);
  try {
    const [subject, address] = JSON.parse((await get("/staff/me.json")).text);
    is(`${email} in another run`, [address, subject === clerk[0]], [email, known]);
  } finally {
    await d.stop();
  }
}

// 4. What a deploy uploads
const folder = join(root, ".hermet", "dev", "default");
is("hermet dev changed nothing in the build", same(built, contents(join(root, "build"))), true);
is("it runs the built Worker, byte for byte", same(new Map([...built].filter(([name]) => contents(join(folder, "worker")).has(name))), contents(join(folder, "worker"))), true);
const marks = ["HermetDevAccess", "hermet-dev-", "--access-email", "generateKey", CLERK, OWNER];
is("the build has nothing of the stand-in", [...built].flatMap(([name, bytes]) => marks.filter((mark) => bytes.includes(mark)).map((mark) => `${name}: ${mark}`)), []);
is("no private key is in a file", [...contents(join(root, ".hermet")), ...built].filter(([, bytes]) => bytes.includes("PRIVATE KEY") || /"d"\s*:\s*"[\w-]{40}/.test(bytes.toString("latin1"))).map(([name]) => name), []);
for (const command of ["build", "deploy"]) {
  const r = spawnSync("hermet", [command, "--access-email", CLERK], { cwd: root, encoding: "utf8", env: { ...process.env, CLOUDFLARE_API_TOKEN: "", CLOUDFLARE_ACCOUNT_ID: "" } });
  is(`hermet ${command} does not take --access-email`, [r.status !== 0, (r.stdout + r.stderr).includes("--access-email")], [true, true]);
}
done();
