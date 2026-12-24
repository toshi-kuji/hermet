## 付録M　書店のページを英語と日本語で作る

英語の営業時間を先に公開し、日本語訳が翌日にできたら、どのURLで何が読めるでしょうか。第9章のあとで、サイトを2回ビルドして比べてみましょう。書店の実習とは別のフォルダを使います。

### Markdownのページを2つ用意する

起動中のサーバーを止め、第2章で作った `bookshop` で次のコマンドを実行します。`docs` テンプレートには記事が2つあり、そのままビルドできます。

```sh
hermet new shelfdocs --template docs --hermet-path ./hermet
cd shelfdocs
mkdir content/en
mkdir content/ja
mv content/index.md content/en/index.md
mv content/about.md content/en/about.md
```

`Cargo.toml` の `[dependencies]` にある `hermet` の行で、`features = ["markdown"]` だけを `features = ["markdown", "locales"]` に変えます。パスは残してください。これで言語の機能を使えるようになりました。次に、サイトが使う言語を宣言します。`src/manifest.rs` 全体を次の内容にします。

```rust
use hermet::App;

#[derive(Clone, Copy, Debug, PartialEq, Eq, hermet::Locale)]
pub enum Lang {
    #[locale(default)]
    En,
    Ja,
}

pub fn app() -> App<Lang> {
    App::new(hermet::generated!())
        .locales()
        .markdown(hermet::markdown!("content").at("/"), hermet::markdown::page)
}
```

ここでは英語を既定にしました。英語のページは元のURLのままで、日本語のページには `/ja/` が付きます。フォルダ名は言語タグと大文字・小文字までそろえます。それぞれのフォルダ内で相対パスが同じなら、同じ記事の翻訳として扱われます。

移動した英語の2ファイルを書き換え、日本語のトップページを新しく作ります。見出しやリンクも含めて次のように書きます。

**`content/en/index.md`**

```markdown
+++
title = "Hidamari Books"
description = "Our book of the month"
order = 1
+++

# Hidamari Books

Our book of the month is *A Walk Under the Stars*.

[About the shop](about.md)
```

**`content/en/about.md`**

```markdown
+++
title = "About the shop"
description = "Opening hours at Hidamari Books"
order = 2
+++

# About the shop

We open at 10 a.m. every day.
```

**`content/ja/index.md`**

```markdown
+++
title = "ひだまり書店"
description = "今月の一冊を紹介します"
order = 1
+++

# ひだまり書店

今月の一冊は『星空の散歩』です。
```

### 翻訳がそろう前にビルドする

```sh
hermet check --full
hermet build
```

`rendered 3 page(s)` と、`content/ja` と `about.md` を示す警告を探します。`.hermet/public/` の中を次の表と比べてください。

| ファイル | URL | 1回目の結果 |
|---|---|---|
| `en/index.md` | `/` | 英語のトップ |
| `en/about.md` | `/about/` | 英語の営業時間 |
| `ja/index.md` | `/ja/` | 日本語のトップ |
| `ja/about.md` | `/ja/about/` | 未生成（404） |

Hermetが公開するのは自分で書いた記事です。日本語の一覧には、まだ「お店について」がありません。いま相対リンク `[お店について](about.md)` を書くと、`ja/` にリンク先が見つからずビルドが止まります。先に次のページを作りましょう。

**`content/ja/about.md`**

```markdown
+++
title = "お店について"
description = "ひだまり書店の営業時間"
order = 2
+++

# お店について

毎朝10時に開店します。
```

`content/ja/index.md` の末尾に空行を1行入れてから、リンクを加えます。

```markdown
[お店について](about.md)
```

```sh
hermet build
hermet dev
```

今回は4ページです。`Ready:` に出たアドレスの `/ja/` を開き、「お店について」をクリックします。`/ja/about/` に「毎朝10時に開店します。」と表示されます。ページのソースで `html` 要素に `lang="ja"` と `dir="ltr"` があることを確かめましょう。`/` から英語のリンクも試し、**Ctrl+C** で止めます。

全言語の記事がそろってから公開したいときは、`.at("/")` の直後に `.require_all_languages()` を足します。訳がない場合や、訳が下書きのままの場合にビルドが止まります。

### 「次の記事」はどこで訳す？

標準ページの一覧には、表示中の言語の記事が並びます。「Next」などの案内文は英語です。案内文も訳すには、Hermetのソースにある [`examples/markdown/src/pages/doc.rs`](../../../../examples/markdown/src/pages/doc.rs) を参考に、自分のページ関数を用意します。引数の型は `&MarkdownPage<Lang>` です。関数の中で文言を選べます。

```rust
let next_label = match page.locale() {
    Lang::En => "Next article",
    Lang::Ja => "次の記事",
};
```

`next_label` をテンプレートのフィールドとして渡し、`page.next()` で次の記事が取れたときだけリンクに添えます。言語の切り替えには `page.url_in(Lang::Ja)` を使えます。日本語訳があればそのURL、なければ `None` です。英語の営業時間のページでは、1回目と2回目で何が返るでしょうか。

### フォームや会員ページを追加したら

第14章と第25章を終えたら、ここに戻ってきてください。Hermetのソースから [`examples/languages-checks/src/pages/contact.html`](../../../../examples/languages-checks/src/pages/contact.html) と [`examples/languages-checks/src/lib.rs`](../../../../examples/languages-checks/src/lib.rs) を開き、日本語の問い合わせフォームで入力を間違えたときの流れを追います。

1. POSTするフォームの中にある `{hermet:lang-field}` を探します。ここに `hermet-lang` という隠しフィールドが1つ出力されます。日本語のページなら値は `ja` です。
2. `.form(Form::at("/checks/contact", send))` と、ハンドラーの `send` を探します。フィールドがない場合や複数ある場合、値が空の場合や未宣言の言語を指定した場合は、ハンドラーを呼ぶ前に400を返します。利用者は宣言済みの別の言語に値を変えられます。言語は表示にだけ使い、会員かどうかや操作の権限は別に確認します。
3. `state.worded(wording(ctx.locale()))` を探します。入力の誤りを伝える文言はサイト側で各言語のものを用意します。`ctx.invalid_page` を使うと、その言語でフォームをもう一度表示し、ステータスは422になります。

同じRustファイルで `.with_locale::<Lang>()` も探してみましょう。メールログインでは、アドレスを送ったフォームの言語でメールを作ります。会員ページからログインを始めた場合、検証済みの `next` があれば、コード入力時に言語が変わっても元の会員ページに戻ります。

**英語のページを読むと、日本語のページまでキャッシュされる？**　リクエスト時に作るページは、言語ごとにURLが違います。英語版を読んだだけでは、日本語版のキャッシュは作られません。`Lang::purges(&path)` で、各言語のキャッシュの削除対象をまとめて指定できます。この付録のMarkdownのページは静的ファイルです。記事を編集して再ビルドし、公開するときに新しいファイルをデプロイします。
