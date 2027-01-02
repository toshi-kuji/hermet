// Exercises the post-deploy website smoke check against a local HTTP server, without external network access.
//   node --test .github/scripts/smoke-website.test.mjs
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import http from "node:http";
import path from "node:path";
import { test } from "node:test";

const SCRIPT = path.join(import.meta.dirname, "smoke-website.mjs");

const DEFAULT_ROUTES = {
  "/": {
    status: 200,
    headers: { "content-type": "text/html; charset=utf-8" },
    body: '<!doctype html><html lang="en" dir="ltr"><head><link rel="canonical" href="https://hermet.build/"></head><body>Hermet</body></html>',
  },
  "/guide": {
    status: 200,
    headers: { "content-type": "text/html; charset=utf-8" },
    body: '<!doctype html><html lang="en" dir="ltr"><head><link rel="canonical" href="https://hermet.build/guide"></head><body>Guide</body></html>',
  },
  "/ja": {
    status: 200,
    headers: { "content-type": "text/html; charset=utf-8" },
    body: '<!doctype html><html lang="ja" dir="ltr"><head><link rel="canonical" href="https://hermet.build/ja"></head><body>Hermet</body></html>',
  },
  "/book/": {
    status: 200,
    headers: { "content-type": "text/html; charset=utf-8" },
    body: '<!doctype html><html lang="en" dir="ltr"><head><link rel="canonical" href="https://hermet.build/book/"></head><body>Book</body></html>',
  },
  "/llms.txt": {
    status: 200,
    headers: { "content-type": "text/plain; charset=utf-8" },
    body: "# Hermet\n\n- [Full guide](https://hermet.build/llms-full.txt): Everything.\n",
  },
  "/sitemap.xml": {
    status: 200,
    headers: { "content-type": "application/xml; charset=utf-8" },
    body: '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n<url><loc>https://hermet.build/</loc></url>\n</urlset>\n',
  },
};

async function withServer(handler, fn) {
  const counts = new Map();
  const server = http.createServer((req, res) => {
    const pathname = req.url ?? "/";
    const count = (counts.get(pathname) ?? 0) + 1;
    counts.set(pathname, count);
    if (handler && handler(req, res, count)) return;
    const entry = DEFAULT_ROUTES[pathname];
    if (!entry) {
      res.writeHead(404, { "content-type": "text/plain" });
      res.end("not found");
      return;
    }
    res.writeHead(entry.status, entry.headers);
    res.end(entry.body);
  });

  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address();
  const origin = `http://127.0.0.1:${port}`;
  try {
    await fn({ origin, counts });
  } finally {
    server.closeAllConnections?.();
    await new Promise((resolve) => server.close(resolve));
  }
}

function runSmoke(args) {
  return new Promise((resolve) => {
    execFile(process.execPath, [SCRIPT, ...args], { encoding: "utf8" }, (err, stdout, stderr) => {
      resolve({
        code: err ? (typeof err.code === "number" ? err.code : 1) : 0,
        stdout,
        stderr,
      });
    });
  });
}

test("passing routes exit 0 and report all canonical routes", async () => {
  await withServer(null, async ({ origin, counts }) => {
    const result = await runSmoke(["--origin", origin, "--retries", "1", "--backoff-ms", "5"]);
    assert.equal(result.code, 0, result.stderr);
    for (const route of Object.keys(DEFAULT_ROUTES)) {
      assert.equal(counts.get(route), 1, route);
      assert.match(result.stdout, new RegExp(`OK\\s+${route.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} \\(200, `));
    }
    assert.match(result.stdout, /6\/6 routes verified/);
  });
});

test("retries recover after transient 503 responses", async () => {
  await withServer(
    (req, res, count) => {
      if (req.url === "/guide" && count <= 2) {
        res.writeHead(503, { "content-type": "text/plain" });
        res.end("edge propagating");
        return true;
      }
      return false;
    },
    async ({ origin, counts }) => {
      const result = await runSmoke(["--origin", origin, "--retries", "3", "--backoff-ms", "5"]);
      assert.equal(result.code, 0, result.stderr);
      assert.equal(counts.get("/guide"), 3);
      assert.match(result.stdout, /OK\s+\/guide\b.*3 attempts/);
    },
  );
});

test("exits non-zero when retries are exhausted on persistent 503", async () => {
  await withServer(
    (req, res) => {
      if (req.url === "/book/") {
        res.writeHead(503, { "content-type": "text/plain" });
        res.end("unavailable");
        return true;
      }
      return false;
    },
    async ({ origin, counts }) => {
      const result = await runSmoke(["--origin", origin, "--retries", "2", "--backoff-ms", "5"]);
      assert.notEqual(result.code, 0);
      assert.equal(counts.get("/book/"), 3);
      assert.match(result.stderr, /FAIL \/book\/ \(HTTP 503, 3 attempts\)/);
    },
  );
});

test("exits non-zero immediately on 404", async () => {
  await withServer(
    (req, res) => {
      if (req.url === "/ja") {
        res.writeHead(404, { "content-type": "text/html; charset=utf-8" });
        res.end("Not Found");
        return true;
      }
      return false;
    },
    async ({ origin, counts }) => {
      const result = await runSmoke(["--origin", origin, "--retries", "3", "--backoff-ms", "5"]);
      assert.notEqual(result.code, 0);
      assert.equal(counts.get("/ja"), 1);
      assert.match(result.stderr, /FAIL \/ja \(HTTP 404, 1 attempt\)/);
    },
  );
});

test("exits non-zero on redirect without following it", async () => {
  await withServer(
    (req, res) => {
      if (req.url === "/ja") {
        res.writeHead(301, { location: "/ja/" });
        res.end();
        return true;
      }
      return false;
    },
    async ({ origin, counts }) => {
      const result = await runSmoke(["--origin", origin, "--retries", "2", "--backoff-ms", "5"]);
      assert.notEqual(result.code, 0);
      assert.equal(counts.get("/ja"), 1);
      assert.match(result.stderr, /FAIL \/ja \(HTTP 301 \(location: \/ja\/\), 1 attempt\)/);
    },
  );
});

test("exits non-zero on wrong Content-Type", async () => {
  await withServer(
    (req, res) => {
      if (req.url === "/llms.txt") {
        res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
        res.end(DEFAULT_ROUTES["/llms.txt"].body);
        return true;
      }
      return false;
    },
    async ({ origin, counts }) => {
      const result = await runSmoke(["--origin", origin, "--retries", "2", "--backoff-ms", "5"]);
      assert.notEqual(result.code, 0);
      assert.equal(counts.get("/llms.txt"), 1);
      assert.match(result.stderr, /FAIL \/llms\.txt \(unexpected Content-Type "text\/html; charset=utf-8"/);
    },
  );
});

test("exits non-zero on missing body marker", async () => {
  await withServer(
    (req, res) => {
      if (req.url === "/ja") {
        res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
        res.end('<!doctype html><html lang="en"><head><link rel="canonical" href="https://hermet.build/ja"></head></html>');
        return true;
      }
      return false;
    },
    async ({ origin, counts }) => {
      const result = await runSmoke(["--origin", origin, "--retries", "2", "--backoff-ms", "5"]);
      assert.notEqual(result.code, 0);
      assert.equal(counts.get("/ja"), 1);
      assert.match(result.stderr, /FAIL \/ja \(missing expected body marker "<html lang=\\"ja\\""/);
    },
  );
});

test("exits non-zero on request timeout", async () => {
  const timers = [];
  try {
    await withServer(
      (req, res) => {
        if (req.url === "/sitemap.xml") {
          const timer = setTimeout(() => {
            if (!res.writableEnded) {
              res.writeHead(200, DEFAULT_ROUTES["/sitemap.xml"].headers);
              res.end(DEFAULT_ROUTES["/sitemap.xml"].body);
            }
          }, 1_000);
          timers.push(timer);
          return true;
        }
        return false;
      },
      async ({ origin, counts }) => {
        const result = await runSmoke(["--origin", origin, "--timeout-ms", "50", "--retries", "1", "--backoff-ms", "5"]);
        assert.notEqual(result.code, 0);
        assert.equal(counts.get("/sitemap.xml"), 2);
        assert.match(result.stderr, /FAIL \/sitemap\.xml \(request timed out, 2 attempts\)/);
      },
    );
  } finally {
    for (const timer of timers) clearTimeout(timer);
  }
});
