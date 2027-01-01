import worker from "./MAIN_MODULE";
export * from "./MAIN_MODULE";

// A Preview is not for search engines. Cloudflare adds this on workers.dev, and not on a custom domain.
export default class extends worker {
  async fetch(request) {
    const response = await super.fetch(request);
    if (response.webSocket) return response;
    const marked = new Response(response.body, response);
    marked.headers.set("X-Robots-Tag", "noindex");
    return marked;
  }
}
