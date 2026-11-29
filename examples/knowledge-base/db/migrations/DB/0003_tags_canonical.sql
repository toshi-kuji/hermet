-- The tags column in its one form: valid tags joined by commas, with no spaces ("islands,cache,basics"). The sample rows
-- had ", " between tags. The article page and the tag pages both read the column literally from here on
-- (src/tags.rs: canonical, of_column; src/articles.rs: tagged).
UPDATE articles SET tags = replace(tags, ' ', '');
