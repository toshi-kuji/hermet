-- Apply the six-product limit to existing histories, including inactive users.
-- Rank products by their last view, so repeated views occupy only one place.
DELETE FROM recent_views
WHERE seq NOT IN (
    SELECT last_view FROM (
        SELECT max(seq) AS last_view,
               row_number() OVER (PARTITION BY user_id ORDER BY max(seq) DESC) AS position
        FROM recent_views
        GROUP BY user_id, product_id
    )
    WHERE position <= 6
);
