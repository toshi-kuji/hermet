// A page's load function registered as it is with Page::at (no PageBody; src/pages/direct_check.rs), in a running Worker:
//  1. load(RouteParams) -> Result<Option<View>>: Some is a 200 with the view's whole document, None is a 404
//  2. load(Member) -> Result<View> behind only_for: a guest is sent to the login page, and each member type gets the
//     page rendered for its own type
//  3. load(Shared, Member): the same
//  4. load() whose view has a Server Island wired in its template (islands { … }; prototype): the Island arrives once
//  5. a Load returning plain data (not a template), turned into that document with .map: the same, once
//
// Usage: with hermet dev --port 8788 running in the site folder,
//   node tests/direct.cjs [http://127.0.0.1:8788]
const { execFileSync } = require("child_process");

const base = (process.argv[2] || "http://127.0.0.1:8788").replace(/\/$/, "");

function curl(args) {
  const out = execFileSync("curl", ["-sS", "-i", "--noproxy", "127.0.0.1", ...args], { encoding: "utf8" }).replace(/^HTTP\/[\d.]+ 200 Connection established\r\n(?:.*\r\n)*?\r\n/i, "");
  const at = out.indexOf("\r\n\r\n");
  const head = out.slice(0, at);
  return {
    status: Number(head.split(" ")[1]),
    location: (head.match(/^location: (.*)$/im) || [])[1]?.trim(),
    cookie: (head.match(/^set-cookie: (__Host-hermet-session=[^;]+)/im) || [])[1],
    renderer: (head.match(/^x-hermet-renderer-cache-control: (.*)$/im) || [])[1]?.trim(),
    body: out.slice(at + 4),
  };
}
const login = (name) => curl(["-X", "POST", base + "/login", "-H", "content-type: application/x-www-form-urlencoded", "-H", "sec-fetch-site: same-origin", "--data", `name=${name}&next=%2Fabout`]).cookie;
const text = (r) => (r.body.match(/<p data-check="([^"]*)">([^<]*)<\/p>/) || []).slice(1).join(": ");

const some = curl([base + "/checks/direct/1"]);
const none = curl([base + "/checks/direct/2"]);
const guest = curl([base + "/checks/direct-member"]);
const regular = login(`direct-${Date.now().toString(36)}`);
const vip = login("vip");
const asRegular = curl([base + "/checks/direct-member", "-H", `cookie: ${regular}`]);
const asVip = curl([base + "/checks/direct-member", "-H", `cookie: ${vip}`]);
const sharedRegular = curl([base + "/checks/direct-member-shared", "-H", `cookie: ${regular}`]);
const sharedVip = curl([base + "/checks/direct-member-shared", "-H", `cookie: ${vip}`]);
const withIsland = curl([base + "/checks/direct-island", "-H", "accept-encoding: identity"]);
const plainData = curl([base + "/checks/plain-data", "-H", "accept-encoding: identity"]);
const patches = (r, name) => r.body.split(`<hermet-patch for="${name}"`).length - 1;

const checks = [
  ["load returning Some: 200, the view's whole document (its own <head> and <body>, not the shop's layout)", some.status === 200 && text(some) === "by-id: direct page 1" && /^<!doctype html>/i.test(some.body) && some.body.includes("<title>Direct registration check</title>") && !some.body.includes('data-island="header"')],
  ["its cache is the one the manifest chose (Cache::Ttl(60))", some.renderer === "public, max-age=60"],
  ["load returning None: 404", none.status === 404 && !none.body.includes("direct page")],
  ["load(Member) behind only_for: a guest is sent to the login page", guest.status === 302 && (guest.location || "").startsWith("/login")],
  ["load(Member): a regular member gets the page rendered for regular", asRegular.status === 200 && text(asRegular) === "member: member type: regular"],
  ["load(Member): a vip member gets the page rendered for vip", asVip.status === 200 && text(asVip) === "member: member type: vip"],
  ["load() with an Island wired in its template: 200, its own document, and the Island's fragment exactly once (and no other)", withIsland.status === 200 && withIsland.body.includes('<p data-check="direct-island-page">direct page with an Island</p>') && patches(withIsland, "direct-island") === 1 && withIsland.body.includes("The Island wired in the page's template arrived.") && (withIsland.body.match(/<hermet-patch for=/g) || []).length === 1],
  ["plain data turned into the document with .map: 200, and the document's Island exactly once (and no other)", plainData.status === 200 && plainData.body.includes('<p data-check="direct-island-page">plain data mapped to a document</p>') && patches(plainData, "direct-island") === 1 && (plainData.body.match(/<hermet-patch for=/g) || []).length === 1],
  ["load(Shared, Member): rendered per member type too", sharedRegular.status === 200 && text(sharedRegular) === "member-shared: member type: regular" && sharedVip.status === 200 && text(sharedVip) === "member-shared: member type: vip"],
];
let ng = 0;
for (const [name, ok] of checks) {
  if (!ok) ng++;
  console.log(`${ok ? "OK  " : "NG  "} ${name}`);
}
console.log(JSON.stringify({ some: [some.status, text(some), some.renderer], none: none.status, guest: [guest.status, guest.location], regular: [asRegular.status, text(asRegular)], vip: [asVip.status, text(asVip)], shared: [text(sharedRegular), text(sharedVip)], withIsland: [withIsland.status, patches(withIsland, "direct-island")], plainData: [plainData.status, patches(plainData, "direct-island")] }));
process.exit(ng ? 1 : 0);
