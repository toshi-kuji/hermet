// hermet dev: the stand-in for a Rate Limiting binding. workerd has no such binding of its own. This module is the
// binding itself (a wrapped binding): the site's code calls env.BRAKE.limit({ key }) on the object made here.
//
// It counts exactly: with a limit of 3, three calls with one key pass in a period and the fourth is refused. Cloudflare
// does not: it counts approximately and per location, and more calls than the limit can pass. What is the same: the
// count is per key, bindings with the same namespace share their counts, and the answer is { success }.
//
// A period is a fixed stretch of the clock (for 60 seconds, each minute): the count starts again when the next begins.
// The counts are kept in memory and are gone when hermet dev stops.
//
// innerBindings: NAME (the binding's name), RULES (the binding as the configuration writes it: namespace_id, and
// simple with limit and period).

// namespace -> key -> { period: which period of the clock, count }
const counts = new Map();

class Ratelimit {
  #name;
  #namespace;
  #limit;
  #period;

  constructor(name, rules) {
    this.#name = name;
    this.#namespace = String(rules.namespace_id ?? "");
    this.#limit = Number(rules.simple?.limit ?? 0);
    this.#period = Number(rules.simple?.period ?? 60);
  }

  async limit(options) {
    if (!options || typeof options !== "object" || typeof options.key !== "string") {
      throw new TypeError("Failed to execute 'limit' on 'Ratelimit': the argument is an object with a 'key' that is a string.");
    }
    const delta = options.delta === undefined ? 1 : options.delta;
    if (!Number.isInteger(delta) || delta < 1) throw new TypeError("Failed to execute 'limit' on 'Ratelimit': 'delta' is a whole number of 1 or more.");

    let keys = counts.get(this.#namespace);
    if (!keys) counts.set(this.#namespace, (keys = new Map()));
    const period = Math.floor(Date.now() / (this.#period * 1000));
    // Counts of periods that are over are dropped, so the map does not grow with every key ever seen
    for (const [key, entry] of keys) if (entry.period !== period) keys.delete(key);

    const entry = keys.get(options.key) ?? { period, count: 0 };
    if (entry.count + delta > this.#limit) {
      console.log(`hermet dev: ${this.#name} refused a call (limit ${this.#limit} per ${this.#period} s; counted exactly here, approximately on Cloudflare)`);
      return { success: false };
    }
    entry.count += delta;
    keys.set(options.key, entry);
    return { success: true };
  }
}

export default function (env) {
  return new Ratelimit(env.NAME, env.RULES || {});
}
