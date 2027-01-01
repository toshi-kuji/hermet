// hermet dev: the images binding. Nothing is resized here, and Cloudflare is not called: the original comes back as it is,
// under the type its first bytes say. The binding is workerd's own (cloudflare-internal:images-api), which sends each image
// here as a form: the original in `image`, and what was asked for in `transforms`, `output_format` and `output_quality`.
// What Cloudflare refuses by its size or its kind is refused here with the same number.
// ERROR (only for Hermet's own tests): a service whose /error is the number to fail with, or "" for none.
const KINDS = [
  ["image/png", /^\x89PNG\r\n\x1a\n/],
  ["image/jpeg", /^\xff\xd8\xff/],
  ["image/gif", /^GIF8/],
  ["image/webp", /^RIFF[^]{4}WEBP/],
  ["image/avif", /^[^]{4}ftypavi[fs]/],
];
const refused = (code, text) => new Response(`ERROR ${code}: ${text}`, { status: 400, headers: { "cf-images-binding": `err=${code}` } });

let said = false;
export default {
  async fetch(request, env) {
    const form = await request.formData();
    if (env.ERROR) {
      const code = (await (await env.ERROR.fetch("http://test/error")).text()).trim();
      if (code === "500") return new Response("down", { status: 500 });
      if (code) return refused(code, "an error for a test");
    }
    const image = form.get("image");
    const bytes = new Uint8Array(await (typeof image === "string" ? new Blob([image]) : image).arrayBuffer());
    if (bytes.length > 20_000_000) return refused(9402, "the original has more than 20,000,000 bytes");
    const start = String.fromCharCode(...bytes.subarray(0, 16));
    const kind = KINDS.find(([, begins]) => begins.test(start));
    if (!kind) return refused(9412, "not an image hermet dev knows (PNG, JPEG, GIF, WebP, AVIF)");
    if (!said) {
      said = true;
      console.log("hermet dev does not resize images: each one is sent as its original. On Cloudflare they have the declared widths.");
    }
    return new Response(bytes, { headers: { "content-type": kind[0] } });
  },
};
