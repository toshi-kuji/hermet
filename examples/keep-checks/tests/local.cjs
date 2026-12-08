// The test site on hermet dev, where one run stands for one deploy: every cached response is a MISS and then a HIT under
// the key the Gate names for it, and Purge::Page removes the kept page and nothing else. What a deploy does to each is
// seen on Cloudflare only (tests/deploys.cjs).
//
// Usage, in this folder after hermet build:
//   sh ../../scripts/with-hermet-dev.sh 8795 /fixed default node tests/local.cjs http://127.0.0.1:8795
const { request, check, failures } = require("./http.cjs");

const base = (process.argv[2] || "http://127.0.0.1:8795").replace(/\/$/, "");
const get = (path) => request(base, path);

// /fixed was requested once already (the script that starts hermet dev waits for it): both of its answers here are from the cache
for (const path of ["/kept", "/timed", "/fixed", "/stamp.txt"]) {
  const first = get(path);
  const second = get(path);
  check(`${path}: answered from the cache the second time, with the first render`, first.status === 200 && second.status === 200 && second.cache === "HIT" && !!first.made && second.made === first.made,
    `${first.status} ${first.cache} ${first.made} -> ${second.status} ${second.cache} ${second.made}`);
}
const build = request(base, "/build");
check("GET /build answers which build this is (none named here)", build.status === 200 && build.body === '""', `${build.status} ${build.body}`);

const before = { kept: get("/kept"), timed: get("/timed") };
const purge = request(base, "/purge", "POST");
check("POST /purge: Purge::Page(/kept) is done", purge.status === 200 && purge.body === '"Done"', `${purge.status} ${purge.body}`);
const after = { kept: get("/kept"), timed: get("/timed") };
check("the kept page is rendered again after its purge", after.kept.cache === "MISS" && after.kept.made !== before.kept.made, `${before.kept.made} -> ${after.kept.cache} ${after.kept.made}`);
check("another page stays cached", after.timed.cache === "HIT" && after.timed.made === before.timed.made, `${before.timed.made} -> ${after.timed.cache} ${after.timed.made}`);

if (failures()) {
  console.log(`${failures()} check(s) failed`);
  process.exit(1);
}
