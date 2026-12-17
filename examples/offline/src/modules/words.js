// A module of the site (src/modules/): the JS of content/journal/layout.html loads it where it is used, with
// import("words"). The site's import map names it, and the pages of that folder add their own JS to the same map.
export const count = (text) => (text.match(/\S+/g) || []).length;
