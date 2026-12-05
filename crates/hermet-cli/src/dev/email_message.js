// hermet dev: the EmailMessage of `cloudflare:email` (the older way to send: raw MIME text with an envelope). The local
// workerd has the public module and not the internal one it imports, so this stands in for it; the stand-in of the
// sending binding (email.js) reads the fields kept here.
export class EmailMessage {
  constructor(from, to, raw) {
    this.from = from;
    this.to = to;
    this.raw = raw;
  }
}
export default { EmailMessage };
