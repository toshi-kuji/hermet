// Tests of the Worker's reader of the record of languages (src/langs.js, #302) in Node.js.
// Usage: node crates/hermet-build/tests/langs_js.cjs
//
// Runs the real langs.js in a vm context, with the record it imports (hermet-langs.bin) given as an ArrayBuffer:
//  1. The record whose bytes hermet-syntax's writer is tested to give (langs_record.rs, the_form_of_a_record): each
//     path is found with its mask, a path not in it is null.
//  2. A record of 100,000 paths, written here in the same form: every path is found, and the time of the check when
//     the isolate starts is printed.
//  3. A record written for another number of languages than the site's throws at each lookup, for a path in it and for
//     one not in it. A record that cannot be read throws at each lookup, with the reason, and never answers: a wrong
//     start, another version, a header of no language, offsets or an entry past the end, an entry not where the one
//     before it ends, bytes after the last entry, two paths out of order, and one path twice.
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const SOURCE = fs.readFileSync(path.join(__dirname, "..", "src", "langs.js"), "utf8");
const IMPORT = 'import data from "./hermet-langs.bin";';
assert.ok(SOURCE.includes(IMPORT), "langs.js imports the record");

// The lookup of a Worker of `languages` languages whose record is `bytes`: langs.js as the isolate starts it, with the
// import given
function lookupOf(bytes, languages) {
  const data = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  const context = { data, Uint8Array, DataView, TextEncoder, Math, Error };
  context.globalThis = context;
  vm.runInNewContext(SOURCE.replace(IMPORT, ""), context);
  return (p) => context.__hermetLangsOf(p, languages);
}

// The bytes of 1. (hermet-syntax: write(2, {"/posts/a": 0b01, "": 0b11}))
const FORM = Buffer.concat([
  Buffer.from("HMLR"),
  Buffer.from([1, 2, 1, 0, 2, 0, 0, 0, 0x14, 0, 0, 0, 0x17, 0, 0, 0, 0, 0, 3, 8, 0]),
  Buffer.from("/posts/a"),
  Buffer.from([1]),
]);

// A record of `entries` ([path, mask]) in the form of langs_record.rs, with the entries in the order given (so that
// one out of order can be written). sorted() puts them in the order of their paths' bytes, as the writer does
function write(languages, entries) {
  const width = Math.ceil(languages / 8);
  const paths = entries.map(([p]) => Buffer.from(p, "utf8"));
  const size = 12 + 4 * entries.length + paths.reduce((n, p) => n + 2 + p.length + width, 0);
  const out = Buffer.alloc(size);
  out.write("HMLR", 0, "latin1");
  out[4] = 1;
  out[5] = languages;
  out[6] = width;
  out.writeUInt32LE(entries.length, 8);
  let at = 12 + 4 * entries.length;
  entries.forEach(([, m], i) => {
    out.writeUInt32LE(at, 12 + 4 * i);
    out.writeUInt16LE(paths[i].length, at);
    paths[i].copy(out, at + 2);
    for (let b = 0; b < width; b++) out[at + 2 + paths[i].length + b] = Number((BigInt(m) >> BigInt(8 * b)) & 0xffn);
    at += 2 + paths[i].length + width;
  });
  return out;
}
const sorted = (entries) => [...entries].sort(([a], [b]) => Buffer.compare(Buffer.from(a, "utf8"), Buffer.from(b, "utf8")));

let checks = 0;
function check(name, f) {
  f();
  checks += 1;
  console.log(`OK  ${name}`);
}
const mask = (found) => (found === null ? null : [...found]);

// 1.
check("the record of hermet-syntax's writer: each path with its mask, and null for a path not in it", () => {
  assert.deepEqual(write(2, sorted([["/posts/a", 0b01], ["", 0b11]])), FORM, "this test writes the form hermet-syntax writes");
  const of = lookupOf(FORM, 2);
  assert.deepEqual(mask(of("")), [3]);
  assert.deepEqual(mask(of("/posts/a")), [1]);
  for (const p of ["/", "/posts", "/posts/a/", "/posts/b", "/posts/"]) assert.equal(of(p), null, p);
});

check("paths that are not ASCII, and masks of more than one byte", () => {
  const of = lookupOf(write(20, sorted([["/記事/a", 1 << 19], ["/z", 1], ["/a", (1 << 8) | 1]])), 20);
  assert.deepEqual(mask(of("/記事/a")), [0, 0, 8]);
  assert.deepEqual(mask(of("/a")), [1, 1, 0]);
  assert.equal(of("/記事"), null);
});

// 2.
check("a record of 100,000 paths: every path is found", () => {
  const entries = [];
  for (let i = 0; i < 100000; i++) entries.push([`/posts/${String(i).padStart(6, "0")}-a-title-of-some-length`, (i % 3) + 1]);
  const bytes = write(2, entries);
  const start = process.hrtime.bigint();
  const of = lookupOf(bytes, 2);
  const ms = Number(process.hrtime.bigint() - start) / 1e6;
  console.log(`    ${bytes.length} bytes; the module ran (with its check) in ${ms.toFixed(1)} ms`);
  for (let i = 0; i < 100000; i += 997) assert.deepEqual(mask(of(entries[i][0])), [(i % 3) + 1]);
  assert.equal(of("/posts/100000-a-title-of-some-length"), null);
});

check("a record written for another number of languages than the site's: an error for a path in it and for one not in it", () => {
  // FORM is for 2 languages; its masks are one byte wide, as they would be for any number up to 8
  for (const languages of [1, 3, 8, 9]) {
    const of = lookupOf(FORM, languages);
    for (const p of ["/posts/a", "/posts/zzz"]) {
      assert.throws(() => of(p), (e) => e.message === `it was written for 2 languages, and the site has ${languages}. Build the Worker again with hermet build`, `${languages} ${p}`);
    }
  }
});

// 3.
const broken = (name, bytes, says) =>
  check(`refused: ${name}`, () => {
    const of = lookupOf(bytes, 2);
    for (const p of ["", "/posts/a"]) assert.throws(() => of(p), (e) => e.message === `the record of languages is broken: ${says}`, name);
  });
const changed = (f) => {
  const b = Buffer.from(FORM);
  f(b);
  return b;
};
broken("another start", changed((b) => (b[0] = 0x58)), "it does not start with HMLR");
broken("too short to start", FORM.subarray(0, 8), "it does not start with HMLR");
broken("another version", changed((b) => (b[4] = 2)), "its version is 2, and this Worker reads version 1");
broken("no language", changed((b) => (b[5] = 0)), "its header does not describe 1 to 64 languages");
broken("a mask of another width", changed((b) => (b[6] = 2)), "its header does not describe 1 to 64 languages");
broken("more offsets than the record holds", changed((b) => b.writeUInt32LE(9, 8)), "its offsets go past its end");
broken("an entry not where the one before it ends", changed((b) => b.writeUInt32LE(0x18, 16)), "entry 1 is not where the one before it ends");
broken("an entry past the end", FORM.subarray(0, FORM.length - 1), "entry 1 goes past its end");
broken("bytes after the last entry", Buffer.concat([FORM, Buffer.from([0])]), "there are bytes after its last entry");
broken("two paths out of order", write(2, [["/posts/b", 1], ["/posts/a", 1]]), "entry 1 is not after the one before it in the order of the paths");
broken("a path before a shorter path it starts with", write(2, [["/posts/a/", 1], ["/posts/a", 1]]), "entry 1 is not after the one before it in the order of the paths");
broken("one path twice", write(2, [["/posts/a", 1], ["/posts/a", 2]]), "entry 1 is not after the one before it in the order of the paths");
broken("one path twice, after others", write(2, [["", 1], ["/a", 1], ["/b", 1], ["/b", 1]]), "entry 3 is not after the one before it in the order of the paths");

console.log(`all OK (${checks} checks)`);
