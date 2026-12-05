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
// Bindings share counts when they have the same namespace and the same period. Two bindings with one namespace and
// different periods (10 and 60 seconds) count apart here: their stretches of the clock differ, so one count cannot
// stand for both, and a call through one must not end the other's count. What Cloudflare does in that case was not
// measured.
//
// innerBindings: NAME (the binding's name), RULES (the binding as the configuration writes it: namespace_id, and
// simple with limit and period).

// namespace and period length -> { period: which period of the clock, keys: key -> count }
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

    const period = Math.floor(Date.now() / (this.#period * 1000));
    const shared = `${this.#period} ${this.#namespace}`;
    let state = counts.get(shared);
    // The counts of a period that is over are dropped whole, so the map does not grow with every key ever seen
    if (!state || state.period !== period) counts.set(shared, (state = { period, keys: new Map() }));

    const count = state.keys.get(options.key) ?? 0;
    if (count + delta > this.#limit) {
      console.log(`hermet dev: ${this.#name} refused a call (limit ${this.#limit} per ${this.#period} s; counted exactly here, approximately on Cloudflare)`);
      return { success: false };
    }
    state.keys.set(options.key, count + delta);
    return { success: true };
  }
}

export default function (env) {
  return new Ratelimit(env.NAME, env.RULES || {});
}
