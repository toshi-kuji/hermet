// Prints one line per URL of urls.txt and method (GET, HEAD, POST): the status, the headers run.sh compares and the
// first 8 hex digits of the body's MD5. Usage: node answers.mjs <port>
// Node sends each path byte for byte. curl does not on every machine (the one on Windows runners sent /%c3%a9/ as
// /%C3%A9/), and one process for all the requests takes seconds where a shell loop took minutes on Windows.
import fs from "node:fs";
import http from "node:http";
import crypto from "node:crypto";
import path from "node:path";
const port = process.argv[2];
const names = ["location", "content-type", "cache-control", "x-content-type-options", "x-page", "x-user", "x-all", "x-old", "x-proxy", "x-from", "x-h", "x-hh"];
const ask = (method, url) => new Promise((resolve, reject) => {
  const req = http.request({ host: "127.0.0.1", port, method, path: url, headers: { accept: "*/*" }, timeout: 10000 }, (res) => {
    const parts = [];
    res.on("data", (c) => parts.push(c));
    res.on("end", () => {
      let line = `${method} ${url} -> ${res.statusCode}`;
      for (const n of names) {
        const values = [];
        for (let i = 0; i < res.rawHeaders.length; i += 2) if (res.rawHeaders[i].toLowerCase() === n) values.push(res.rawHeaders[i + 1].replace(`127.0.0.1:${port}`, "HOST"));
        if (values.join(",")) line += ` | ${n}: ${values.join(",")}`;
      }
      if (method !== "HEAD") line += ` | body ${crypto.createHash("md5").update(Buffer.concat(parts)).digest("hex").slice(0, 8)}`;
      resolve(line);
    });
    res.on("error", reject);
  });
  req.on("timeout", () => req.destroy(new Error("no answer in 10 s")));
  req.on("error", reject);
  req.end();
});
(async () => {
  for (const url of fs.readFileSync(path.join(import.meta.dirname, "urls.txt"), "utf8").split("\n")) {
    if (!url) continue;
    for (const method of ["GET", "HEAD", "POST"]) {
      try { console.log(await ask(method, url)); } catch (e) { console.error(`no answer for ${method} ${url}: ${e.message}`); process.exit(1); }
    }
  }
})();
