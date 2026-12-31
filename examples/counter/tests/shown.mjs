/** The number the page shows; null when it is not there exactly once. */
export function shownIn(html) {
  const found = [...html.matchAll(/<p class="count">Count: <strong>(\d+)<\/strong><\/p>/g)];
  return found.length === 1 ? Number(found[0][1]) : null;
}
