-- Sample posts for stage 1: the published ones match the articles in the articles table. Some titles hold a comma, a
-- double quote, or start with "-", to show how the CSV keeps them as text.
INSERT INTO posts (id, author, author_name, title, status, slug, updated_at) VALUES
(1, 'alice', 'alice', 'Shared HTML and Islands', 'published', 'shared-html-and-islands', '2026-11-02'),
(2, 'alice', 'alice', 'Caching until the next deploy', 'published', 'caching-until-the-next-deploy', '2026-11-06'),
(3, 'alice', 'alice', 'Where state lives', 'published', 'state-lives-on-the-server', '2026-11-26'),
(4, 'alice', 'alice', 'Layouts, frames, and the header Island', 'draft', NULL, '2026-11-27'),
(5, 'bob', 'bob', 'Purging cached pages by tag', 'published', 'purging-by-tag', '2026-11-10'),
(6, 'bob', 'bob', 'Forms and the 303', 'published', 'forms-and-the-303', '2026-11-14'),
(7, 'bob', 'bob', 'Why "same origin" matters for GET APIs', 'submitted', NULL, '2026-11-25'),
(8, 'carol', 'carol', 'Searching with a GET API', 'published', 'search-with-a-get-api', '2026-11-18'),
(9, 'carol', 'carol', 'Downloads for one user', 'published', 'downloads-for-one-user', '2026-11-22'),
(10, 'carol', 'carol', '-- notes on webhooks, to sort out', 'draft', NULL, '2026-11-28');
