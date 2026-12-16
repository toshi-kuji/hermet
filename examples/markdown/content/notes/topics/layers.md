# Layers

The CSS of a page is in layers, in this order, and a later one wins:

```css
@layer markdown-default, global, layout, components, pages, markdown;
```

The standard CSS is in `markdown-default`, so a rule of the site's `src/global.css` wins over it. A `style.css` at
the folder's root is in `markdown`, and wins over both.[^important]

[^important]: With `!important` the order of layers is the other way round, as CSS has it.
