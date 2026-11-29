-- Sample articles for stage 1. Each one is the published version of a post in the POSTS database (same author and slug).
INSERT INTO articles (slug, title, summary, body, author, tags, published_at) VALUES
('shared-html-and-islands', 'Shared HTML and Islands', 'Why a page is split into HTML that everyone shares and the parts that differ per visitor.',
'A Hermet page is rendered on the server. The part that is the same for every visitor is rendered by the Renderer and kept in Workers Cache, so the next visitor gets it without running the page''s code again.

What differs per visitor, such as a login state or a cart, is a Server Island. The Gate renders it for each request and streams it after the shared HTML, in the same response.

Behaviour in the browser is a Client Island: a custom element with a small script. It never carries data that belongs to one user.',
'alice', 'islands, cache, basics', '2026-11-02'),
('caching-until-the-next-deploy', 'Caching until the next deploy', 'Pages that change only when the code changes can stay cached until the next deploy.',
'A page whose content ships with the code, such as an about page, can use .until_deploy(). Its HTML stays in Workers Cache until a new version of the Worker is deployed, because the version is part of the cache key.

Pages that read data use a TTL instead, and can be purged by tag when the data changes.',
'alice', 'cache, deploy', '2026-11-06'),
('purging-by-tag', 'Purging cached pages by tag', 'Give pages tags, then purge every page with a tag when the data behind it changes.',
'A page can carry tags, for example "articles" and "article-purging-by-tag". When a form or a scheduled job changes the data, it purges by tag, and the next request renders the page again.

Purge is rate-limited. When a purge is refused, the page stays as it was until its TTL ends, so choose a TTL you can live with.',
'bob', 'cache, purge', '2026-11-10'),
('forms-and-the-303', 'Forms and the 303', 'A form changes data on the server and sends the browser to the next page with a 303.',
'A form handler can only answer with a redirect. The browser then asks for the next page with a GET, and that page is rendered from the data as it is now. This is Post/Redirect/Get.

Hermet checks that a form''s POST comes from the same site before the handler runs.',
'bob', 'forms, security', '2026-11-14'),
('search-with-a-get-api', 'Searching with a GET API', 'Pages do not receive the query string, so a search goes through a read-only GET API.',
'The HTML of a page is shared, so it cannot depend on what one visitor typed. A search box is a Client Island that sends the words to Api::get, which receives the query, reads the shared data and is never cached.

The words go into the SQL as bound values, and % and _ in a word match themselves.',
'carol', 'search, api', '2026-11-18'),
('downloads-for-one-user', 'Downloads for one user', 'Download::private serves a file only to a signed-in user, and only that user''s rows.',
'A private download needs a session: without one, Hermet answers 401 and never calls the handler. The handler chooses the rows by the session''s user, never by anything in the request.

A CSV of your own posts is built in memory and returned with File::bytes. A field that a spreadsheet would read as a formula gets a leading quote.',
'carol', 'downloads, csv, sessions', '2026-11-22'),
('state-lives-on-the-server', 'Where state lives', 'Most Hermet sites need no client-side store: the server puts together what each page needs.',
'Each navigation is a new page from the server, so nothing in browser memory has to be carried over. A form changes the one copy of the data on the server and the 303 shows the result.

What stays in the browser is what is happening on screen: editing, reviewing, sending, a menu open.',
'alice', 'state, basics', '2026-11-26');
