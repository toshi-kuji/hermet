// The record of the languages each URL of a list was written in (#302), as the Worker reads it. Static generation puts
// this module, the record (hermet-langs.bin, a data module) and a line that imports this module at the top of the main
// module into the Worker, only when the site's render program wrote a record. The form is in hermet-syntax
// (langs_record.rs): "HMLR", the version, the languages, the bytes of a mask, a zero byte, the number of entries, the
// offset of each entry, then the entries in the order of their paths' bytes (u16 length, the path, the mask). All
// little-endian. The record is checked when it is placed; here, again, when the isolate starts, so that a record that
// cannot be read is an error at each lookup and never an answer.
import data from "./hermet-langs.bin";

const bytes = new Uint8Array(data);
const view = new DataView(data);
const encoder = new TextEncoder();

function check() {
  if (bytes.length < 12 || bytes[0] !== 0x48 || bytes[1] !== 0x4d || bytes[2] !== 0x4c || bytes[3] !== 0x52) return "it does not start with HMLR";
  if (bytes[4] !== 1) return `its version is ${bytes[4]}, and this Worker reads version 1`;
  const languages = bytes[5];
  if (languages < 1 || languages > 64 || bytes[6] !== Math.ceil(languages / 8) || bytes[7] !== 0) return "its header does not describe 1 to 64 languages";
  const count = view.getUint32(8, true);
  let expected = 12 + 4 * count;
  if (expected > bytes.length) return "its offsets go past its end";
  for (let i = 0; i < count; i++) {
    if (view.getUint32(12 + 4 * i, true) !== expected) return `entry ${i} is not where the one before it ends`;
    if (expected + 2 > bytes.length) return `entry ${i} goes past its end`;
    expected += 2 + view.getUint16(expected, true) + bytes[6];
    if (expected > bytes.length) return `entry ${i} goes past its end`;
  }
  if (expected !== bytes.length) return "there are bytes after its last entry";
  return null;
}

const broken = check();
const width = broken ? 0 : bytes[6];
const count = broken ? 0 : view.getUint32(8, true);

function compareAt(at, key) {
  const len = view.getUint16(at, true);
  const n = Math.min(len, key.length);
  for (let i = 0; i < n; i++) {
    const d = bytes[at + 2 + i] - key[i];
    if (d !== 0) return d;
  }
  return len - key.length;
}

// The mask of the languages `path` was written in (a Uint8Array of the mask's bytes), or null when it was written in
// none. Throws when the record cannot be read.
globalThis.__hermetLangsOf = (path) => {
  if (broken) throw new Error(`the record of languages is broken: ${broken}`);
  const key = encoder.encode(path);
  let lo = 0;
  let hi = count - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >>> 1;
    const at = view.getUint32(12 + 4 * mid, true);
    const c = compareAt(at, key);
    if (c === 0) {
      const start = at + 2 + view.getUint16(at, true);
      return bytes.slice(start, start + width);
    }
    if (c < 0) lo = mid + 1;
    else hi = mid - 1;
  }
  return null;
};
