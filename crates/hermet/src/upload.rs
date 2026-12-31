//! A file from an HTML form, stored in R2 as it arrives (`Form::upload`, Issue #610).
//!
//! A `multipart/form-data` body does not say how long its file is, and R2 has to know before the first byte. So the file
//! is the last field of the form: its length is then what is left of the body's `Content-Length` without the closing line.
//! The file goes to R2 in one put, piece by piece. The put fails as a whole when the body turns out to be another one
//! (a field after the file, a connection that broke): R2 then has nothing of it.
//!
//! The reading of the body is pure and is tested natively.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use futures_util::stream;
use wasm_bindgen::{JsCast, JsValue};
use worker::js_sys::{ArrayBuffer, Function, Object, Promise, Reflect, Uint8Array};
use worker::{Error, Headers, Request, Response, Result};

use crate::{BodyLimit, FileKind, FormData, Reject, BODY_LIMIT, R2};

/// How many bytes from its start a file is read to before the handler is called ([`IncomingFile::first_bytes`])
const FIRST_BYTES: usize = 512;
const FIELD_AFTER: &str = "a field comes after the file: write the file field last in the form, and give no name to a button after it";
const TOO_MANY: &str = "the fields beside the file are over 64 KiB";
const BROKEN: &str = "the body is not a whole multipart form";

/// Which field of a form has the file, where the file goes, and how large it may be: the second argument of [`crate::Form::upload`].
#[derive(Clone, Copy)]
pub struct Upload {
    pub(crate) bucket: R2,
    pub(crate) field: &'static str,
    pub(crate) limit: BodyLimit,
}

impl Upload {
    /// The file of the field `field`, up to `limit` bytes, to the R2 bucket `bucket`:
    /// `Upload::to(PHOTOS, "photo", BodyLimit::mib(10))`. The limit is of the file, and not of the whole body. The other fields together have 64 KiB,
    /// as in every form.
    ///
    /// Cloudflare has a limit of its own for the whole request, by the plan of the zone (100 MB on Free and Pro), and
    /// answers a larger one itself.
    pub fn to(bucket: impl Into<R2>, field: &'static str, limit: BodyLimit) -> Self {
        assert!(!field.is_empty(), "Upload::to names no field");
        Upload { bucket: bucket.into(), field, limit }
    }
}

/// What came in the file field of a form ([`crate::Form::upload`]).
pub enum SentFile {
    /// A file within the limit. Nothing of it is stored yet: [`IncomingFile::store`]
    File(IncomingFile),
    /// No file was chosen
    Nothing,
    /// The file is over the limit of [`Upload::to`]. Nothing of it can be stored
    TooLarge,
}

/// A file that is arriving. It is in R2 once the handler calls [`IncomingFile::store`], and nowhere if it does not.
pub struct IncomingFile {
    name: String,
    content_type: String,
    size: u64,
    first: Vec<u8>,
    source: Source,
    bucket: worker::Bucket,
    stored: Stored,
}

/// The bytes of the body, read in pieces of up to 64 KiB (a BYOB reader). `Request::stream` gives pieces of
/// 4 KiB, and each one crosses between JavaScript and Wasm: storing 10 MiB on `hermet dev` took workerd 146 ms of CPU
/// time that way, its local R2 included, and takes 83 ms this way (2026-12-30).
struct Body {
    reader: JsValue,
    read: Function,
    buffer: Option<ArrayBuffer>,
}

impl Body {
    fn of(req: &Request) -> Result<Option<Body>> {
        let Some(stream) = req.inner().body() else { return Ok(None) };
        let options = Object::new();
        Reflect::set(&options, &"mode".into(), &"byob".into())?;
        let get: Function = Reflect::get(&stream, &"getReader".into())?.dyn_into()?;
        let reader = get.call1(&stream, &options)?;
        let read = Reflect::get(&reader, &"read".into())?.dyn_into()?;
        Ok(Some(Body { reader, read, buffer: None }))
    }

    /// The next piece. `None` at the end, and after an error
    async fn next(&mut self) -> Option<Result<Vec<u8>>> {
        let buffer = self.buffer.take().unwrap_or_else(|| ArrayBuffer::new(64 * 1024));
        let answer: std::result::Result<Option<Vec<u8>>, JsValue> = async {
            let view = Uint8Array::new(&buffer);
            let promise: Promise = self.read.call1(&self.reader, &view)?.dyn_into()?;
            let got = wasm_bindgen_futures::JsFuture::from(promise).await?;
            if Reflect::get(&got, &"done".into())?.is_truthy() {
                return Ok(None);
            }
            let value: Uint8Array = Reflect::get(&got, &"value".into())?.dyn_into()?;
            let bytes = value.to_vec();
            let returned = value.buffer();
            if returned.byte_length() > 0 {
                self.buffer = Some(returned);
            }
            Ok(Some(bytes))
        }
        .await;
        answer.map_err(Error::from).transpose()
    }
}

/// The body from the first byte of the file on, checked as it is read.
struct Rest {
    /// What was read before the handler was called
    first: Option<Vec<u8>>,
    body: Body,
    end: FileEnd,
}

impl Rest {
    /// The next bytes of the file, and whether they are the last. The last of them wait for the end of the body.
    async fn next(&mut self) -> std::result::Result<(Vec<u8>, bool), &'static str> {
        loop {
            let chunk = match self.first.take() {
                Some(first) => Some(Ok(first)),
                None => self.body.next().await,
            };
            match chunk {
                Some(Ok(chunk)) => {
                    if let Some(bytes) = self.end.push(chunk)? {
                        return Ok((bytes, false));
                    }
                }
                Some(Err(_)) => return Err(BROKEN),
                None => return Ok((self.end.finish()?, true)),
            }
        }
    }
}

/// `None` once [`IncomingFile::store`] took it. What it did not take, [`run`] reads
type Source = Rc<RefCell<Option<Rest>>>;
/// The key of the object this request made
type Stored = Rc<RefCell<Option<String>>>;

impl IncomingFile {
    /// The size in bytes, known before the file is read.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The name the browser sent, such as `holiday.png`. It is input from the visitor, of any length and with any character:
    /// show it as text, and do not make the object's key or a path from it.
    pub fn sent_name(&self) -> &str {
        &self.name
    }

    /// The content type the browser sent. It is input from the visitor, and is not stored: what the file is served as is
    /// the site's decision ([`IncomingFile::store`]).
    pub fn sent_type(&self) -> &str {
        &self.content_type
    }

    /// The start of the file: 512 bytes, or the whole file if it is shorter. For telling a kind of file by the bytes it
    /// begins with, such as `\x89PNG\r\n\x1a\n`. Such a start does not prove that the rest is a sound file of that kind.
    pub fn first_bytes(&self) -> &[u8] {
        &self.first
    }

    /// A new name for an object, from 128 random bits: 32 characters of `0-9a-f`.
    pub fn random_name(&self) -> std::result::Result<String, Reject> {
        Ok(crate::runtime::random_16()?.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// Stores the file in the bucket of [`Upload::to`] under `key`, as it arrives: the Worker never holds all of it.
    /// `kind` is the content type R2 keeps with the object. No kind is one a browser runs as a page.
    ///
    /// - A `key` that already has an object is an error (500), and that object stays as it is. Use a new key for each file
    ///   ([`IncomingFile::random_name`])
    /// - A body that breaks off, or that has a field after the file, is `Reject::BadRequest`, and nothing is stored
    /// - If the handler answers `Err(…)` after this, Hermet deletes the object again
    pub async fn store(self, key: &str, kind: FileKind) -> std::result::Result<(), Reject> {
        let internal = |why: String| Reject::Internal(Error::RustError(why));
        if key.is_empty() || key.len() > 1024 {
            return Err(internal(format!("IncomingFile::store: the key has {} bytes (R2 takes 1 to 1024)", key.len())));
        }
        let IncomingFile { size, source, bucket, stored, .. } = self;
        let broken = Rc::new(Cell::new(None));
        let body = file_stream(source, broken.clone());
        let put = bucket
            .put(key, worker::FixedLengthStream::wrap(body, size))
            .http_metadata(worker::HttpMetadata { content_type: Some(kind.content_type().to_string()), ..Default::default() })
            // Only where there is no object yet
            .only_if(worker::Conditional { etag_does_not_match: Some("*".into()), ..Default::default() })
            .execute()
            .await;
        match (put, broken.get()) {
            (Ok(Some(_)), _) => {
                *stored.borrow_mut() = Some(key.to_string());
                Ok(())
            }
            (_, Some(why)) => {
                worker::console_warn!("an upload was not stored: {why}");
                Err(Reject::BadRequest)
            }
            (Ok(None), None) => Err(internal(format!("IncomingFile::store: the key {key:?} already has an object. Use a new key for each file"))),
            (Err(e), None) => Err(Reject::Internal(e)),
        }
    }
}

/// The bytes of the file alone, for R2.
fn file_stream(source: Source, broken: Rc<Cell<Option<&'static str>>>) -> impl stream::Stream<Item = Result<Vec<u8>>> {
    let rest = source.borrow_mut().take();
    stream::unfold(rest, move |rest| {
        let broken = broken.clone();
        async move {
            let mut rest = rest?;
            match rest.next().await {
                Ok((bytes, last)) => Some((Ok(bytes), (!last).then_some(rest))),
                Err(why) => {
                    broken.set(Some(why));
                    Some((Err(Error::RustError(why.into())), None))
                }
            }
        }
    })
}

/// Calls the site's handler. `None` when the form is not one a page of the site sent (its language, a 400).
pub(crate) type Call<'a> = Box<dyn FnOnce(FormData, SentFile) -> std::pin::Pin<Box<dyn std::future::Future<Output = std::result::Result<Response, Reject>>>> + 'a>;

/// Reads the form up to its file, calls the handler, and deletes what one that answers `Err` stored. Who may send the
/// form and the declared limits were checked before this (`write` in runtime.rs).
pub(crate) async fn run(upload: Upload, req: Request, bucket: worker::Bucket, call: Call<'_>) -> std::result::Result<Response, Reject> {
    let refused = |status: u16, text: &str, why: &str| -> std::result::Result<Response, Reject> {
        worker::console_warn!("an upload was refused with {status}: {why}");
        Ok(crate::runtime::plain(status, text)?)
    };
    let headers: Headers = req.headers().clone();
    let content_type = headers.get("content-type")?.unwrap_or_default();
    let Some(boundary) = boundary(&content_type) else {
        return refused(400, "Bad Request", "the content type names no boundary");
    };
    // A browser always says how long a form is
    let Some(length) = headers.get("content-length")?.and_then(|v| v.parse::<u64>().ok()) else {
        return refused(411, "Length Required", "no Content-Length");
    };
    let Some(mut body) = Body::of(&req)? else {
        return refused(400, "Bad Request", BROKEN);
    };
    let mut buf: Vec<u8> = Vec::new();
    let head = loop {
        match read_head(&buf, boundary, upload.field) {
            Step::Ready(head) => break head,
            Step::Bad(why) => return refused(400, "Bad Request", why),
            Step::More if buf.len() > BODY_LIMIT => return refused(413, "Payload Too Large", TOO_MANY),
            Step::More => {}
        }
        match body.next().await {
            Some(Ok(chunk)) => buf.extend_from_slice(&chunk),
            Some(Err(_)) | None => return refused(400, "Bad Request", BROKEN),
        }
    };
    // The last piece that was read can go past it
    if head.end > BODY_LIMIT {
        return refused(413, "Payload Too Large", TOO_MANY);
    }
    let source: Source = Rc::default();
    let mut left = 0;
    let stored = Stored::default();
    let sent = match head.file {
        None => SentFile::Nothing,
        Some(file) => {
            let end = FileEnd::new(boundary);
            let Some(size) = length.checked_sub((head.end + end.closing.len()) as u64) else {
                return refused(400, "Bad Request", BROKEN);
            };
            let end = FileEnd { size, ..end };
            left = size;
            buf.drain(..head.end);
            let wanted = (size + end.closing.len() as u64).min((FIRST_BYTES + end.closing.len()) as u64) as usize;
            while buf.len() < wanted {
                match body.next().await {
                    Some(Ok(chunk)) => buf.extend_from_slice(&chunk),
                    Some(Err(_)) | None => return refused(400, "Bad Request", BROKEN),
                }
            }
            // A short file with a field after it is seen here, before the handler runs. One further on is seen by store(),
            // or below when the handler does not call it
            if end.delimiter.find(&buf).is_some_and(|at| (at as u64) < size) {
                return refused(400, "Bad Request", FIELD_AFTER);
            }
            let first = buf[..buf.len().min(FIRST_BYTES).min(size as usize)].to_vec();
            *source.borrow_mut() = Some(Rest { first: Some(buf), body, end });
            if file.name.is_empty() && size == 0 {
                SentFile::Nothing
            } else if size > upload.limit.bytes() as u64 {
                SentFile::TooLarge
            } else {
                SentFile::File(IncomingFile { name: file.name, content_type: file.content_type, size, first, source: source.clone(), bucket: bucket.clone(), stored: stored.clone() })
            }
        }
    };
    let answer = call(head.fields, sent).await;
    // A file the handler did not store is read to its end and dropped, up to twice the limit: a browser that is still
    // sending when the connection closes may show an error of its own in place of the answer. The form is checked on the
    // way as store() checks it, so that a field after the file is a 400 whatever the handler answered. An error of the
    // site stays one: it belongs in the log
    let unread = source.borrow_mut().take();
    if let Some(mut rest) = unread.filter(|_| left <= 2 * upload.limit.bytes() as u64) {
        let checked = loop {
            match rest.next().await {
                Ok((_, false)) => {}
                Ok((_, true)) => break Ok(()),
                Err(why) => break Err(why),
            }
        };
        if let Err(why) = checked {
            while let Some(Ok(_)) = rest.body.next().await {}
            if !matches!(answer, Err(Reject::Internal(_))) {
                return refused(400, "Bad Request", why);
            }
        }
    }
    let made = stored.borrow_mut().take();
    if let (Err(_), Some(key)) = (&answer, made) {
        if let Err(e) = bucket.delete(&key).await {
            worker::console_error!("the form was refused after its file was stored, and the object {key:?} could not be deleted: {e}");
        }
    }
    answer
}

/// The boundary of a `multipart/form-data` content type: 1 to 70 of the characters RFC 2046 allows, without the space.
fn boundary(content_type: &str) -> Option<&str> {
    let value = content_type.split(';').skip(1).find_map(|p| {
        let (name, value) = p.trim().split_once('=')?;
        name.trim().eq_ignore_ascii_case("boundary").then_some(value.trim())
    })?;
    let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
    let ok = (1..=70).contains(&value.len()) && value.bytes().all(|c| c.is_ascii_alphanumeric() || b"'()+_,-./:=?".contains(&c));
    ok.then_some(value)
}

/// The start of a form's body: its fields, up to the first byte of the file.
#[derive(Debug, PartialEq)]
struct Head {
    fields: FormData,
    /// `None` when the form ended without a file field
    file: Option<FileHead>,
    /// Where the fields end in the body, and the file begins if there is one
    end: usize,
}

#[derive(Debug, PartialEq)]
struct FileHead {
    name: String,
    content_type: String,
}

#[derive(Debug, PartialEq)]
enum Step {
    /// The part read so far ends before the file begins
    More,
    Ready(Head),
    Bad(&'static str),
}

fn read_head(body: &[u8], boundary: &str, file_field: &str) -> Step {
    let delimiter = format!("\r\n--{boundary}");
    let delimiter = delimiter.as_bytes();
    let mut fields = Vec::new();
    // The first delimiter has no line break before it
    let first = &delimiter[2..];
    if body.len() < first.len() {
        return if first.starts_with(body) { Step::More } else { Step::Bad(BROKEN) };
    }
    if !body.starts_with(first) {
        return Step::Bad(BROKEN);
    }
    let mut at = first.len();
    loop {
        match body.get(at..at + 2) {
            None => return Step::More,
            Some(b"--") => return Step::Ready(Head { fields: FormData::from_pairs(fields), file: None, end: at + 2 }),
            Some(b"\r\n") => at += 2,
            Some(_) => return Step::Bad(BROKEN),
        }
        let Some(headers) = find(&body[at..], b"\r\n\r\n") else { return Step::More };
        let Some(part) = std::str::from_utf8(&body[at..at + headers]).ok().and_then(part_headers) else {
            return Step::Bad("a part of the form has no readable name");
        };
        at += headers + 4;
        match part.filename {
            Some(name) if part.name == file_field => {
                let file = FileHead { name, content_type: part.content_type };
                return Step::Ready(Head { fields: FormData::from_pairs(fields), file: Some(file), end: at });
            }
            Some(_) => return Step::Bad("a file came in a field that Upload::to does not name"),
            None if part.name == file_field => return Step::Bad("the field that Upload::to names is not a file"),
            None => {}
        }
        let Some(end) = find(&body[at..], delimiter) else { return Step::More };
        let Ok(value) = std::str::from_utf8(&body[at..at + end]) else {
            return Step::Bad("a field is not UTF-8");
        };
        fields.push((part.name, value.to_string()));
        at += end + delimiter.len();
    }
}

struct Part {
    name: String,
    filename: Option<String>,
    content_type: String,
}

/// The headers of one part, as browsers write them (the HTML standard, "multipart/form-data encoding algorithm").
fn part_headers(headers: &str) -> Option<Part> {
    let (mut name, mut filename, mut content_type) = (None, None, String::new());
    for line in headers.split("\r\n") {
        let (header, value) = line.split_once(':')?;
        if header.eq_ignore_ascii_case("content-type") {
            content_type = value.trim().to_string();
        }
        if header.eq_ignore_ascii_case("content-disposition") {
            let mut rest = value.trim().strip_prefix("form-data")?;
            while let Some(parameter) = rest.trim_start().strip_prefix(';') {
                let (key, after) = parameter.split_once("=\"")?;
                let (value, after) = after.split_once('"')?;
                // The three characters a browser writes in another way inside the quotes
                let value = value.replace("%0A", "\n").replace("%0D", "\r").replace("%22", "\"");
                match key.trim() {
                    "name" => name = Some(value),
                    "filename" => filename = Some(value),
                    _ => {}
                }
                rest = after;
            }
        }
    }
    Some(Part { name: name?, filename, content_type })
}

/// Where the file ends in what is left of the body: after `size` bytes, with the closing line of the form behind it.
struct FileEnd {
    size: u64,
    /// `\r\n--boundary--\r\n`
    closing: Vec<u8>,
    /// Precomputed Horspool matcher for `\r\n--boundary`
    delimiter: Finder,
    seen: u64,
    /// The end of what passed, for a delimiter that lies across two chunks
    before: Vec<u8>,
    /// From the chunk that reaches the end of the file: R2 gets it once the closing line was checked
    held: Vec<u8>,
}

impl FileEnd {
    fn new(boundary: &str) -> Self {
        let closing = format!("\r\n--{boundary}--\r\n").into_bytes();
        let delimiter = Finder::new(&closing[..closing.len() - 4]);
        FileEnd { size: 0, closing, delimiter, seen: 0, before: Vec::new(), held: Vec::new() }
    }

    /// The bytes that can go on, if any.
    fn push(&mut self, chunk: Vec<u8>) -> std::result::Result<Option<Vec<u8>>, &'static str> {
        let overlap = self.delimiter.needle.len() - 1;
        let from = self.seen - self.before.len() as u64;
        self.before.extend_from_slice(&chunk[..chunk.len().min(overlap)]);
        let found = self.delimiter.find(&self.before).map(|at| from + at as u64).or_else(|| self.delimiter.find(&chunk).map(|at| self.seen + at as u64));
        if found.is_some_and(|at| at < self.size) {
            return Err(FIELD_AFTER);
        }
        self.seen += chunk.len() as u64;
        if self.seen > self.size + self.closing.len() as u64 {
            return Err(BROKEN);
        }
        if chunk.len() >= overlap {
            self.before.clear();
            self.before.extend_from_slice(&chunk[chunk.len() - overlap..]);
        } else {
            let extra = self.before.len().saturating_sub(overlap);
            self.before.drain(..extra);
        }
        if self.seen < self.size {
            return Ok((!chunk.is_empty()).then_some(chunk));
        }
        self.held.extend_from_slice(&chunk);
        Ok(None)
    }

    /// The last bytes of the file, once the body ended.
    fn finish(&mut self) -> std::result::Result<Vec<u8>, &'static str> {
        if self.seen != self.size + self.closing.len() as u64 || !self.held.ends_with(&self.closing) {
            return Err(BROKEN);
        }
        self.held.truncate(self.held.len() - self.closing.len());
        Ok(std::mem::take(&mut self.held))
    }
}

#[cfg(test)]
thread_local! {
    static SKIP_TABLE_BUILDS: Cell<usize> = const { Cell::new(0) };
}

/// Precomputed Horspool skip table for a fixed non-empty needle.
struct Finder {
    needle: Vec<u8>,
    skip: [usize; 256],
}

impl Finder {
    fn new(needle: &[u8]) -> Self {
        assert!(!needle.is_empty());
        #[cfg(test)]
        SKIP_TABLE_BUILDS.with(|n| n.set(n.get() + 1));
        let last = needle.len() - 1;
        let mut skip = [needle.len(); 256];
        for (i, b) in needle[..last].iter().enumerate() {
            skip[*b as usize] = last - i;
        }
        Finder { needle: needle.to_vec(), skip }
    }

    fn find(&self, hay: &[u8]) -> Option<usize> {
        let needle = self.needle.as_slice();
        let last = needle.len() - 1;
        if hay.len() < needle.len() {
            return None;
        }
        let mut at = 0;
        while at + last < hay.len() {
            let end = hay[at + last];
            if end == needle[last] && &hay[at..at + last] == &needle[..last] {
                return Some(at);
            }
            at += self.skip[end as usize];
        }
        None
    }
}

/// Where `needle` first is in `hay` (Horspool): a long needle is found without looking at most of the bytes. A file of
/// many megabytes is searched for the boundary.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    assert!(!needle.is_empty());
    if hay.len() < needle.len() {
        return None;
    }
    Finder::new(needle).find(hay)
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: &str = "----WebKitFormBoundaryabc123";

    fn body(parts: &[(&str, Option<&str>, &str)]) -> Vec<u8> {
        let mut out = String::new();
        for (name, filename, value) in parts {
            out += &format!("--{B}\r\nContent-Disposition: form-data; name=\"{name}\"");
            if let Some(filename) = filename {
                out += &format!("; filename=\"{filename}\"\r\nContent-Type: image/png");
            }
            out += &format!("\r\n\r\n{value}\r\n");
        }
        (out + &format!("--{B}--\r\n")).into_bytes()
    }

    fn ready(body: &[u8]) -> Head {
        match read_head(body, B, "photo") {
            Step::Ready(head) => head,
            other => panic!("{other:?}"),
        }
    }

    /// The file as it goes to R2, with the body cut in chunks of `n` bytes
    fn file(body: &[u8], n: usize) -> std::result::Result<Vec<u8>, &'static str> {
        let start = ready(body).end;
        let end = FileEnd::new(B);
        let mut end = FileEnd { size: (body.len() - start - end.closing.len()) as u64, ..end };
        let mut out = Vec::new();
        for chunk in body[start..].chunks(n) {
            if let Some(bytes) = end.push(chunk.to_vec())? {
                out.extend(bytes);
                assert!((out.len() as u64) < end.size, "the end of the file waits for the closing line");
            }
        }
        out.extend(end.finish()?);
        Ok(out)
    }

    #[test]
    fn the_boundary_of_a_content_type() {
        for (value, want) in [
            ("multipart/form-data; boundary=----WebKitFormBoundaryabc123", Some(B)),
            ("multipart/form-data;charset=utf-8; Boundary=\"a b\"", None),
            ("multipart/form-data; boundary=\"a:b\"", Some("a:b")),
            ("multipart/form-data", None),
            ("multipart/form-data; boundary=", None),
        ] {
            assert_eq!(boundary(value), want, "{value}");
        }
        assert_eq!(boundary(&format!("multipart/form-data; boundary={}", "x".repeat(71))), None);
    }

    #[test]
    fn the_fields_and_the_file() {
        let sent = body(&[("caption", None, "Tokyo\r\n--夜"), ("tag", None, ""), ("photo", Some("a%22b.png"), "PNG…")]);
        let head = ready(&sent);
        assert_eq!((head.fields.get("caption"), head.fields.get("tag")), (Some("Tokyo\r\n--夜"), Some("")));
        let f = head.file.unwrap();
        assert_eq!((f.name.as_str(), f.content_type.as_str()), ("a\"b.png", "image/png"));
        assert!(sent[head.end..].starts_with("PNG…".as_bytes()));
        // However much of the body has arrived: more is asked for, and never something else
        for cut in 0..head.end {
            assert_eq!(read_head(&sent[..cut], B, "photo"), Step::More, "{cut}");
        }
        assert_eq!(ready(&body(&[("caption", None, "x")])).file, None);
    }

    #[test]
    fn a_body_that_is_not_such_a_form() {
        let bad = |b: &[u8]| matches!(read_head(b, B, "photo"), Step::Bad(_));
        assert!(bad(b"caption=x"));
        assert!(bad(&body(&[("other", Some("a.png"), "x")])));
        assert!(bad(&body(&[("photo", None, "x")])));
        assert!(bad(format!("--{B}\r\nContent-Type: text/plain\r\n\r\nx").as_bytes()));
        assert!(bad(format!("--{B}x\r\n").as_bytes()));
        let mut latin1 = body(&[("caption", None, "Q")]);
        let at = latin1.iter().position(|b| *b == b'Q').unwrap();
        latin1[at] = 0xe9;
        assert!(bad(&latin1));
    }

    #[test]
    fn the_file_alone_reaches_r2_however_the_body_is_cut() {
        for content in ["", "x", "\r\n", "\r\n--", "line\r\n------WebKitFormBoundaryabc12\r\n----", &"0123456789\r\n--".repeat(300)] {
            let sent = body(&[("caption", None, "c"), ("photo", Some("a.png"), content)]);
            for n in [1, 2, 7, 31, 32, 33, 100, 5000] {
                assert_eq!(file(&sent, n).as_deref(), Ok(content.as_bytes()), "{n}");
            }
        }
    }

    #[test]
    fn a_field_after_the_file_and_a_body_cut_short_are_refused() {
        let sent = body(&[("photo", Some("a.png"), &"x".repeat(100)), ("caption", None, "c")]);
        for n in [1, 7, 32, 64, 5000] {
            assert_eq!(file(&sent, n), Err(FIELD_AFTER), "{n}");
        }
        // Another end than the one browsers write
        let mut other = body(&[("photo", Some("a.png"), "abc")]);
        other.push(b' ');
        assert!(file(&other, 10).is_err());
        let end = FileEnd::new(B);
        let mut end = FileEnd { size: 100, ..end };
        end.push(vec![b'x'; 50]).unwrap();
        assert_eq!(end.finish(), Err(BROKEN));
    }

    #[test]
    fn find_is_the_plain_search() {
        let hay: Vec<u8> = (0..400u32).map(|i| b"ab\r\n-"[(i * i % 7 % 5) as usize]).collect();
        for len in 1..6 {
            for start in 0..50 {
                let needle = &hay[start..start + len];
                assert_eq!(find(&hay, needle), hay.windows(len).position(|w| w == needle));
            }
        }
        assert_eq!((find(b"", b"a"), find(b"abc", b"abcd"), find(b"abc", b"abc")), (None, None, Some(0)));
    }

    #[test]
    fn file_end_matches_find_across_chunk_boundaries_and_rejects_trailing_fields() {
        let delimiter = format!("\r\n--{B}").into_bytes();
        let finder = Finder::new(&delimiter);
        // Delimiter embedded at every split offset around a chunk boundary
        let sent = body(&[("photo", Some("a.png"), &"x".repeat(80)), ("after", None, "v")]);
        let start = ready(&sent).end;
        let tail = &sent[start..];
        let expected_pos = find(tail, &delimiter);
        assert_eq!(finder.find(tail), expected_pos);
        assert!(expected_pos.is_some());
        let delim_at = expected_pos.unwrap();
        // Split right inside the delimiter at every single byte offset
        for split in (delim_at.saturating_sub(2))..=(delim_at + delimiter.len() + 2).min(tail.len()) {
            let mut end = FileEnd::new(B);
            end.size = (tail.len() - end.closing.len()) as u64;
            let first = end.push(tail[..split].to_vec());
            let result = match first {
                Err(e) => Err(e),
                Ok(_) => end.push(tail[split..].to_vec()).and_then(|_| end.finish()),
            };
            assert_eq!(result, Err(FIELD_AFTER), "split at {split}");
        }
        // Valid file with near-match prefixes straddling chunk boundaries
        let tricky = format!("prefix\r\n--{}_almost\r\n--{}\r\nsuffix", &B[..B.len() - 1], &B[..B.len() - 2]);
        let valid = body(&[("photo", Some("a.png"), &tricky)]);
        let vstart = ready(&valid).end;
        let vtail = &valid[vstart..];
        assert_eq!(finder.find(vtail), find(vtail, &delimiter));
        for split in 1..vtail.len() {
            let mut end = FileEnd::new(B);
            end.size = (vtail.len() - end.closing.len()) as u64;
            let mut out = Vec::new();
            if let Some(b) = end.push(vtail[..split].to_vec()).unwrap() {
                out.extend(b);
            }
            if let Some(b) = end.push(vtail[split..].to_vec()).unwrap() {
                out.extend(b);
            }
            out.extend(end.finish().unwrap());
            assert_eq!(out, tricky.as_bytes(), "valid split at {split}");
        }
    }

    #[test]
    fn file_end_builds_skip_table_once_across_multi_megabyte_chunks() {
        SKIP_TABLE_BUILDS.with(|n| n.set(0));
        let size: usize = 4 * 1024 * 1024;
        let mut end = FileEnd::new(B);
        end.size = size as u64;
        assert_eq!(SKIP_TABLE_BUILDS.with(|n| n.get()), 1);

        let chunk = vec![b'a'; 64 * 1024];
        let mut streamed = 0usize;
        for _ in 0..(size / chunk.len()) {
            if let Some(bytes) = end.push(chunk.clone()).unwrap() {
                streamed += bytes.len();
            }
        }
        if let Some(bytes) = end.push(end.closing.clone()).unwrap() {
            streamed += bytes.len();
        }
        streamed += end.finish().unwrap().len();
        assert_eq!(streamed, size);
        assert_eq!(SKIP_TABLE_BUILDS.with(|n| n.get()), 1);
    }
}
