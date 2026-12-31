//! The record of the languages each URL of a list was written in (Issue #302): the URLs of the pages generated at build
//! time from a list (`.prerender_each(…)`, `.prerender_each_dated(…)`) on a site with a prefix on every language. The
//! render program writes it, static generation checks it and puts it into the Worker as a data module, and the Gate reads
//! it to redirect a path without a language only to a language its URL was written in.
//!
//! The form is Hermet's own and can change with a version: a site never reads or writes it.
//!
//! - 12 bytes: `HMLR`, the version (1), the number of the site's languages (1 to 64), the bytes of a mask (the
//!   languages divided by 8, rounded up), a zero byte, the number of entries (`u32`).
//! - The offset of each entry from the start of the record (`u32`).
//! - The entries, in the order of their paths' bytes, each path once: the length of the path (`u16`), the path (UTF-8),
//!   then the mask of its languages: bit `i` is the `i`-th language of `Locale::ALL`, and at least one is set.
//!
//! Every number is little-endian. The same entries make the same bytes.
//!
//! A path is the URL without its language: `/en/posts/a` is `/posts/a`, `/en/posts/a/` is `/posts/a/`, `/en/` is `/`,
//! and `/en` is the empty path.

use std::collections::BTreeMap;

/// The environment variable static generation names the file to write the record to in, for the render program.
pub const ENV: &str = "HERMET_LANGS_RECORD";
/// The record's module in the Worker, beside its main module: a data module, which an import gives as an `ArrayBuffer`.
pub const DATA_MODULE: &str = "hermet-langs.bin";
/// The module that reads it, beside the main module.
pub const JS_MODULE: &str = "hermet-langs.js";
/// The line the main module gets first when the Worker has the record.
pub const IMPORT_LINE: &str = "import \"./hermet-langs.js\";\n";
/// The first line of the module that reads the record: static generation takes out or replaces a file of that name
/// beside the main module only when it begins so (one the site's build wrote is the site's).
pub const JS_MARK: &str = "// hermet-langs.js: the record of languages, written by hermet build.\n";

/// The first bytes of a record: static generation takes out or replaces a file named [`DATA_MODULE`] only when it
/// begins so.
pub const MAGIC: &[u8; 4] = b"HMLR";
/// The version of the form this crate writes and reads.
pub const VERSION: u8 = 1;
const HEADER: usize = 12;

/// The bytes of a mask for `languages` languages.
pub fn mask_bytes(languages: usize) -> usize {
    languages.div_ceil(8)
}

/// The record of `entries` (path → mask) for a site of `languages` languages.
pub fn write(languages: usize, entries: &BTreeMap<String, u64>) -> Result<Vec<u8>, String> {
    if !(1..=64).contains(&languages) {
        return Err(format!(
            "a record of languages is for 1 to 64 languages, not {languages}"
        ));
    }
    let width = mask_bytes(languages);
    let count = u32::try_from(entries.len())
        .map_err(|_| "too many paths for a record of languages".to_string())?;
    let mut body = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len());
    let start = HEADER + 4 * entries.len();
    // A BTreeMap of String is in the order of the paths' bytes, each path once
    for (path, mask) in entries {
        if *mask == 0 || (languages < 64 && mask >> languages != 0) {
            return Err(format!(
                "{path}: the mask {mask:#x} is not one of {languages} languages"
            ));
        }
        let len = u16::try_from(path.len()).map_err(|_| {
            format!("{path}: a path of a record of languages is at most 65535 bytes")
        })?;
        offsets.push(
            u32::try_from(start + body.len())
                .map_err(|_| "a record of languages is at most 4 GiB".to_string())?,
        );
        body.extend_from_slice(&len.to_le_bytes());
        body.extend_from_slice(path.as_bytes());
        body.extend_from_slice(&mask.to_le_bytes()[..width]);
    }
    let mut out = Vec::with_capacity(start + body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&[VERSION, languages as u8, width as u8, 0]);
    out.extend_from_slice(&count.to_le_bytes());
    for offset in offsets {
        out.extend_from_slice(&offset.to_le_bytes());
    }
    out.extend_from_slice(&body);
    Ok(out)
}

/// A record that was read and checked whole ([`read`]).
#[derive(Debug)]
pub struct Record<'a> {
    bytes: &'a [u8],
    languages: usize,
    count: usize,
}

/// Reads a record and checks all of it: the header, the version, each offset and entry, the order of the paths, and
/// each mask. The reason says what is wrong.
pub fn read(bytes: &[u8]) -> Result<Record<'_>, String> {
    let broken = |why: &str| Err(format!("the record of languages is broken: {why}"));
    if bytes.len() < HEADER || &bytes[..4] != MAGIC {
        return broken("it does not start with HMLR");
    }
    if bytes[4] != VERSION {
        return broken(&format!(
            "its version is {}, and this Hermet reads version {VERSION}",
            bytes[4]
        ));
    }
    let languages = usize::from(bytes[5]);
    if !(1..=64).contains(&languages)
        || usize::from(bytes[6]) != mask_bytes(languages)
        || bytes[7] != 0
    {
        return broken("its header does not describe 1 to 64 languages");
    }
    let count = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let start = count
        .checked_mul(4)
        .and_then(|n| n.checked_add(HEADER))
        .filter(|end| *end <= bytes.len());
    let Some(mut expected) = start else {
        return broken("its offsets go past its end");
    };
    let record = Record {
        bytes,
        languages,
        count,
    };
    let mut before: Option<&[u8]> = None;
    for i in 0..count {
        let at = record.offset(i);
        if at != expected {
            return broken(&format!("entry {i} is not where the one before it ends"));
        }
        let Some((path, mask, end)) = record.entry(at) else {
            return broken(&format!("entry {i} goes past its end"));
        };
        if std::str::from_utf8(path).is_err() {
            return broken(&format!("the path of entry {i} is not UTF-8"));
        }
        if mask == 0 || (languages < 64 && mask >> languages != 0) {
            return broken(&format!(
                "the mask of entry {i} is not one of {languages} languages"
            ));
        }
        if before.is_some_and(|before| before >= path) {
            return broken(&format!(
                "entry {i} is not after the one before it in the order of the paths"
            ));
        }
        before = Some(path);
        expected = end;
    }
    if expected != bytes.len() {
        return broken("there are bytes after its last entry");
    }
    Ok(record)
}

impl Record<'_> {
    /// The number of the site's languages the record was written for.
    pub fn languages(&self) -> usize {
        self.languages
    }

    /// The number of paths.
    pub fn len(&self) -> usize {
        self.count
    }

    /// Whether the record has no path.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The mask of the languages `path` was written in, or `None` when it is not in the record.
    pub fn lookup(&self, path: &str) -> Option<u64> {
        let key = path.as_bytes();
        let (mut lo, mut hi) = (0, self.count);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let (found, mask, _) = self.entry(self.offset(mid))?;
            match found.cmp(key) {
                std::cmp::Ordering::Equal => return Some(mask),
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }

    /// Every path and its mask, in the record's order.
    pub fn entries(&self) -> impl Iterator<Item = (&str, u64)> + '_ {
        (0..self.count).filter_map(|i| {
            self.entry(self.offset(i))
                .map(|(path, mask, _)| (std::str::from_utf8(path).unwrap_or(""), mask))
        })
    }

    fn offset(&self, i: usize) -> usize {
        let at = HEADER + 4 * i;
        u32::from_le_bytes(self.bytes[at..at + 4].try_into().unwrap()) as usize
    }

    /// The path, the mask and the end of the entry at `at`, or `None` when it goes past the end.
    fn entry(&self, at: usize) -> Option<(&[u8], u64, usize)> {
        let len = usize::from(u16::from_le_bytes(
            self.bytes.get(at..at + 2)?.try_into().unwrap(),
        ));
        let path = self.bytes.get(at + 2..at + 2 + len)?;
        let width = mask_bytes(self.languages);
        let mask_at = at + 2 + len;
        let mut mask = [0u8; 8];
        mask[..width].copy_from_slice(self.bytes.get(mask_at..mask_at + width)?);
        Some((path, u64::from_le_bytes(mask), mask_at + width))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(list: &[(&str, u64)]) -> BTreeMap<String, u64> {
        list.iter().map(|(p, m)| (p.to_string(), *m)).collect()
    }

    #[test]
    fn writes_and_reads_the_same_entries() {
        let list = entries(&[
            ("/posts/b", 0b01),
            ("/posts/a", 0b11),
            ("", 0b10),
            ("/", 0b01),
            ("/posts/a/", 0b10),
            ("/記事", 0b11),
        ]);
        let bytes = write(3, &list).unwrap();
        // The same entries make the same bytes, whatever order they were added in
        let again: BTreeMap<String, u64> =
            list.iter().rev().map(|(p, m)| (p.clone(), *m)).collect();
        assert_eq!(write(3, &again).unwrap(), bytes);
        assert_eq!(
            &bytes[..12],
            &[b'H', b'M', b'L', b'R', 1, 3, 1, 0, 6, 0, 0, 0]
        );
        let record = read(&bytes).unwrap();
        assert_eq!((record.languages(), record.len()), (3, 6));
        for (path, mask) in &list {
            assert_eq!(record.lookup(path), Some(*mask), "{path}");
        }
        for missing in ["/posts", "/posts/c", "/posts/a//", "/POSTS/a", "x"] {
            assert_eq!(record.lookup(missing), None, "{missing}");
        }
        assert_eq!(
            record.entries().map(|(p, _)| p).collect::<Vec<_>>(),
            ["", "/", "/posts/a", "/posts/a/", "/posts/b", "/記事"]
        );
        // No path at all is a record too
        let empty = write(2, &BTreeMap::new()).unwrap();
        assert!(read(&empty).unwrap().is_empty() && read(&empty).unwrap().lookup("/").is_none());
    }

    /// The bytes of one record, as they are: the Worker's reader (hermet-build's langs.js) is tested on the same bytes
    /// (crates/hermet-build/tests/langs_js.cjs), so that the writer and that reader agree on the form
    #[test]
    fn the_form_of_a_record() {
        let bytes = write(2, &entries(&[("/posts/a", 0b01), ("", 0b11)])).unwrap();
        let mut expected = b"HMLR\x01\x02\x01\x00\x02\x00\x00\x00\x14\x00\x00\x00\x17\x00\x00\x00\x00\x00\x03\x08\x00".to_vec();
        expected.extend_from_slice(b"/posts/a\x01");
        assert_eq!(bytes, expected);
    }

    #[test]
    fn the_mask_takes_the_bytes_the_languages_need() {
        for (languages, width) in [(1, 1), (8, 1), (9, 2), (20, 3), (24, 3), (25, 4), (64, 8)] {
            let top = 1u64 << (languages - 1);
            let bytes = write(languages, &entries(&[("/a", top | 1)])).unwrap();
            assert_eq!(usize::from(bytes[6]), width, "{languages}");
            assert_eq!(bytes.len(), 12 + 4 + 2 + 2 + width, "{languages}");
            assert_eq!(
                read(&bytes).unwrap().lookup("/a"),
                Some(top | 1),
                "{languages}"
            );
        }
        // A mask of no language, or of a language the site does not have, is not written
        assert!(write(3, &entries(&[("/a", 0)]))
            .unwrap_err()
            .contains("not one of 3 languages"));
        assert!(write(3, &entries(&[("/a", 0b1000)]))
            .unwrap_err()
            .contains("not one of 3 languages"));
        assert!(write(0, &BTreeMap::new()).is_err() && write(65, &BTreeMap::new()).is_err());
    }

    #[test]
    fn a_broken_record_is_refused_with_the_reason() {
        let good = write(3, &entries(&[("/a", 1), ("/b", 2), ("/c", 3)])).unwrap();
        let refused = |change: &dyn Fn(&mut Vec<u8>), says: &str| {
            let mut bytes = good.clone();
            change(&mut bytes);
            let why = read(&bytes).unwrap_err();
            assert!(
                why.starts_with("the record of languages is broken: ") && why.contains(says),
                "{says}: {why}"
            );
        };
        refused(&|b| b[0] = b'X', "does not start with HMLR");
        refused(&|b| b.truncate(8), "does not start with HMLR");
        refused(&|b| b[4] = 2, "its version is 2");
        refused(&|b| b[6] = 2, "header");
        refused(&|b| b[5] = 0, "header");
        refused(&|b| b[7] = 1, "header");
        refused(&|b| b[8] = 200, "offsets go past");
        refused(&|b| b[12] += 1, "entry 0 is not where");
        refused(&|b| b.push(0), "bytes after its last entry");
        refused(&|b| b.truncate(b.len() - 1), "goes past its end");
        // The masks: none, and a language past the site's
        let last = good.len() - 1;
        refused(&|b| b[last] = 0, "mask of entry 2");
        refused(&|b| b[last] = 0b1000, "mask of entry 2");
        // Out of order: /b before /a
        refused(
            &|b| {
                let at = 12 + 12 + 2;
                b[at + 1] = b'z';
            },
            "entry 1 is not after",
        );
        // A path that is not UTF-8
        refused(&|b| b[12 + 12 + 3] = 0xff, "not UTF-8");
    }
}
