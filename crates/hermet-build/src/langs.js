// hermet-langs.js: the record of languages, written by hermet build.
// The record of the languages each URL of a list was written in (#302), as the Worker reads it. Static generation puts
// this module, the record (hermet-langs.bin, a data module) and a line that imports this module at the top of the main
// module into the Worker, only when the site's render program wrote a record. The form is in hermet-syntax
// (langs_record.rs): "HMLR", the version, the languages, the bytes of a mask, a zero byte, the number of entries, the
// offset of each entry, then the entries in the order of their paths' bytes (u16 length, the path, the mask). All
// little-endian. The full record (header, offsets, entries, UTF-8 paths, masks, strict byte order, and no trailing
// bytes) is checked when it is placed at build time (hermet-syntax's read). Here, when the isolate starts, only the
// header and offset-table length are checked in O(1) time, and each probed entry's offset and slice bounds are checked
// during binary search. A record that cannot be read is an error at lookup and never an answer. Each lookup is given
// the site's number of languages, and a record written for another number is an error too, whether the path is in it or
// not. A mask is checked when it is found (locale/serve.rs).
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
  if (12 + 4 * count > bytes.length) return "its offsets go past its end";
  return null;
}

const broken = check();
const width = broken ? 0 : bytes[6];
const count = broken ? 0 : view.getUint32(8, true);
const entriesStart = 12 + 4 * count;

function compareAt(at, len, key) {
  const n = Math.min(len, key.length);
  for (let i = 0; i < n; i++) {
    const d = bytes[at + 2 + i] - key[i];
    if (d !== 0) return d;
  }
  return len - key.length;
}

// The mask of the languages `path` was written in (a Uint8Array of the mask's bytes), or null when it was written in
// none. `languages` is the site's number of languages. Throws when the record cannot be read, or was written for
// another number of languages.
globalThis.__hermetLangsOf = (path, languages) => {
  if (broken) throw new Error(`the record of languages is broken: ${broken}`);
  if (languages !== bytes[5]) throw new Error(`it was written for ${bytes[5]} languages, and the site has ${languages}. Build the Worker again with hermet build`);
  const key = encoder.encode(path);
  let lo = 0;
  let hi = count - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >>> 1;
    const at = view.getUint32(12 + 4 * mid, true);
    if (at < entriesStart) throw new Error(`the record of languages is broken: entry ${mid} starts before the entries`);
    if (at + 2 > bytes.length) throw new Error(`the record of languages is broken: entry ${mid} goes past its end`);
    const len = view.getUint16(at, true);
    if (at + 2 + len + width > bytes.length) throw new Error(`the record of languages is broken: entry ${mid} goes past its end`);
    const c = compareAt(at, len, key);
    if (c === 0) {
      const start = at + 2 + len;
      return bytes.slice(start, start + width);
    }
    if (c < 0) lo = mid + 1;
    else hi = mid - 1;
  }
  return null;
};
