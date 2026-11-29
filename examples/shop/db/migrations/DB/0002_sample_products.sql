-- The six sample products (tests/ expect them: product 4 and 6 are out of stock).
INSERT INTO products (id, name, description, price, in_stock, is_new, sort, details_html) VALUES
  ('1', 'Roasted coffee beans 200g', 'Dark roast. Roasted after you order.', 1280, 1, 0, 1, '<h2 id="c-taste">Taste</h2><p>A bold, bitter dark roast that <strong>goes well with milk</strong>.</p><ul><li>Origin: Brazil, Colombia</li><li>Roast: dark (full city)</li></ul><p>Also available as <a href="/products/3">decaf</a>.</p>'),
  ('2', 'Drip bags <pack of 10>', 'Just add hot water. "Easy" & aromatic.', 980, 1, 0, 2, '<p>Single-cup <em>drip bags</em>.</p><table><thead><tr><th scope="col">Cups</th><th scope="col">Hot water</th></tr></thead><tbody><tr><td>1 cup</td><td>140 ml</td></tr></tbody></table>'),
  ('3', 'Decaf 200g', 'A gentle medium roast you can drink at night.', 1380, 1, 1, 3, '<p>Beans with 97% of the caffeine removed.<br>Safe to drink at night.</p>'),
  ('4', 'Seasonal blend 200g', 'A chocolate-like sweetness for winter.', 1480, 0, 1, 4, '<p>A limited winter blend. Roast: <ruby>medium-dark<rp>(</rp><rt>city+</rt><rp>)</rp></ruby>.</p>'),
  ('5', 'Stainless steel dripper', 'A fine-mesh dripper that needs no paper filters.', 3200, 1, 0, 5, '<dl><dt>Material</dt><dd>Stainless steel</dd><dt>Size</dt><dd>For 1 to 4 cups</dd></dl><p>See <a href="https://example.com/dripper">the maker site</a> for how to use it.</p>'),
  ('6', 'Paper filters, 100 pack', 'For 1 to 4 cups.', 420, 0, 0, 6, '');
