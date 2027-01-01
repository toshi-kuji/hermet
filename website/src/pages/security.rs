//! How Hermet handles caching, authentication and browser security (static generation): `/security`. `security.html` is the
//! page in every language, and the words are here, by language. A text can have `code`, `**strong**` and `[a link](/path)`
//! in it (`components::text`).

use hermet::{context, Markup, Result};

use crate::components::text::{self, inline};
use crate::components::{FontPreload, SiteHeader};
use crate::manifest::Lang;

pub struct Security {
    font_preload: Markup,
    header: Markup,
    path: String,
    og_locale: &'static str,
    og_image: &'static str,
    og_alt: &'static str,
    title: &'static str,
    description: &'static str,
    heading: &'static str,
    intro: &'static str,
    mechanisms_title: &'static str,
    mechanisms: Markup,
    application_title: &'static str,
    application: &'static str,
    points: Markup,
    tests_title: &'static str,
    tests: Markup,
    reviews: &'static str,
    report_title: &'static str,
    report: Markup,
    foot: &'static str,
    foot_end: &'static str,
}
hermet::template!(Security, "pages/security.html");

struct Mechanism {
    id: &'static str,
    title: &'static str,
    text: Markup,
    more: Markup,
}
hermet::template!(Mechanism, "pages/security/mechanism.html");

struct Text {
    title: &'static str,
    intro: &'static str,
    mechanisms_title: &'static str,
    /// The `id` (the same in both languages), the heading, the text, and where to read more
    mechanisms: [(&'static str, &'static str, &'static str, &'static str); 5],
    application_title: &'static str,
    application: &'static str,
    points: [&'static str; 6],
    tests_title: &'static str,
    tests: &'static str,
    reviews: &'static str,
    report_title: &'static str,
    report: &'static str,
}

fn text(lang: Lang) -> Text {
    match lang {
        Lang::En => Text {
            title: "Security",
            intro: "How Hermet handles caching, authentication, and browser security.",
            mechanisms_title: "Security mechanisms",
            mechanisms: [
                ("shared-html", "Shared HTML and personal data",
                 "The Shared Renderer makes the HTML that is the same for everyone. It does not receive the visitor's cookies or session. Content for one visitor, such as a name or a cart, is in Server Islands. The Gate renders them on every request, and they are not cached.",
                 "[How it works](/guide/how)"),
                ("access", "Authentication and authorization",
                 "The Gate runs in front of the cache. For a page, form or API with `only_for`, `logged_in` or `cloudflare_access`, it checks access on every request, before a handler runs or a cached copy is used.",
                 "[Members-only pages](https://github.com/toshi-kuji/hermet/blob/main/README.md#members-only-pages) in the README"),
                ("cross-origin", "Cross-origin requests",
                 "The Gate checks where a request to a form, an `Api::post` or an `Api::get` comes from, and answers 403 when it is a page of another website. An `Api::get` with `shared` or `bundled` is public: it answers other websites too, gives everyone the same answer, and has no access to cookies or the session. A `ProgramApi` is for programs: it asks for the token its route declares, or is open to any program where the route says so, and answers 403 to a browser.",
                 "[Forms, APIs, and cache purge](https://github.com/toshi-kuji/hermet/blob/main/README.md#forms-apis-and-cache-purge) in the README"),
                ("escaping", "Context-aware escaping",
                 "Templates escape each value for the place it goes into. HTML that comes from a site's data is checked against a list of allowed tags and attributes before a template accepts it.",
                 "[Trusted HTML](https://github.com/toshi-kuji/hermet/blob/main/README.md#trusted-html) in the README"),
                ("csp", "Content Security Policy",
                 "The build writes a Content Security Policy (CSP) that lists the site's scripts by their hashes. It also requires Trusted Types, in browsers that support them. Event handlers such as `onclick`, and APIs that make HTML from a string in a Client Island, such as `innerHTML`, stop the build.",
                 "[Client Islands](https://github.com/toshi-kuji/hermet/blob/main/README.md#client-islands) in the README"),
            ],
            application_title: "Application-level security",
            application: "These parts depend on the site's code and settings.",
            points: [
                "**Shared data.** Data that a page's `load` reads goes into the shared HTML, for everyone who can open the page. Personal data goes in Server Islands.",
                "**Access to records.** `only_for` checks the member type. The site's code checks who can see or change a record, such as an order.",
                "**Public files and generated pages.** Files of `assets/` that the site names, files in `public/`, and pages generated at build time, are served without the Gate and are public by default. Cloudflare Access on the whole Worker can restrict access to them.",
                "**Input values.** The site's code checks prices, quantities and IDs on the server.",
                "**Scripts and libraries.** The CSP allows the site's own scripts, including the libraries in them.",
                "**Cloudflare account.** Deploy permissions, Cloudflare Access policies and firewall rules are set in Cloudflare.",
            ],
            tests_title: "Testing and security reviews",
            tests: "Hermet's tests cover these mechanisms and [run in CI](https://github.com/toshi-kuji/hermet/actions/workflows/ci.yml).",
            reviews: "Hermet uses AI-assisted security reviews alongside automated tests as part of its development process.",
            report_title: "Reporting a vulnerability",
            report: "See [SECURITY.md](https://github.com/toshi-kuji/hermet/blob/main/SECURITY.md) for private reporting, supported versions and the current state of security review.",
        },
        Lang::Ja => Text {
            title: "セキュリティ",
            intro: "Hermetが、キャッシュ、認証、ブラウザのセキュリティをどう扱うかを説明します。",
            mechanisms_title: "セキュリティの仕組み",
            mechanisms: [
                ("shared-html", "共有HTMLと個人のデータ",
                 "Shared Rendererは、全員に同じHTMLを作ります。訪問者のCookieやセッションは受け取りません。名前やカートのように、1人の訪問者のための内容はServer Islandに入れます。Server Islandは、Gateがリクエストのたびに描画し、キャッシュしません。",
                 "[Hermetの仕組み](/guide/how)"),
                ("access", "認証と認可",
                 "Gateは、キャッシュを参照する前にアクセス権を確認します。`only_for`、`logged_in`、`cloudflare_access`を付けたページ、フォーム、APIでは、リクエストのたびに、ハンドラーを動かす前、キャッシュを使う前に確認します。",
                 "READMEの{en:[Members-only pages](https://github.com/toshi-kuji/hermet/blob/main/README.md#members-only-pages)}（英語）"),
                ("cross-origin", "クロスオリジンのリクエスト",
                 "Gateは、フォーム、`Api::post`、`Api::get`へのリクエストがどこから来たかを確かめ、別のWebサイトのページからであれば403を返します。`shared`か`bundled`を付けた`Api::get`は公開のAPIです。別のWebサイトにも応答し、全員に同じ内容を返し、Cookieやセッションには触れられません。`ProgramApi`はプログラム向けです。ルートで宣言したトークンを求めるか、ルートにそう書いてあればどのプログラムにも応答し、ブラウザには403を返します。",
                 "READMEの{en:[Forms, APIs, and cache purge](https://github.com/toshi-kuji/hermet/blob/main/README.md#forms-apis-and-cache-purge)}（英語）"),
                ("escaping", "文脈に応じたエスケープ",
                 "テンプレートは、値を入れる場所に合わせてエスケープします。サイトのデータから来るHTMLは、許可するタグと属性の一覧と照らし合わせてから、テンプレートが受け付けます。",
                 "READMEの{en:[Trusted HTML](https://github.com/toshi-kuji/hermet/blob/main/README.md#trusted-html)}（英語）"),
                ("csp", "Content Security Policy",
                 "ビルド時に、サイトで使うスクリプトのハッシュを列挙したContent Security Policy（CSP）を生成します。対応しているブラウザでは、Trusted Typesも必須にします。`onclick`のようなイベントハンドラーや、Client Islandで文字列からHTMLを作るAPI（`innerHTML`など）があると、ビルドが止まります。",
                 "READMEの{en:[Client Islands](https://github.com/toshi-kuji/hermet/blob/main/README.md#client-islands)}（英語）"),
            ],
            application_title: "アプリケーション側のセキュリティ",
            application: "次の部分は、サイトのコードと設定によって決まります。",
            points: [
                "**共有データ。**ページの`load`が読んだデータは共有HTMLに入り、そのページを開ける全員に届きます。個人のデータはServer Islandに入れます。",
                "**レコードへのアクセス。**`only_for`が確かめるのは会員の種類です。注文などのレコードを誰が見たり変えたりできるかは、サイトのコードで確かめます。",
                "**公開ファイルと生成したページ。**`assets/`のうちサイトから参照したファイル、`public/`のファイル、ビルド時に生成したページは、Gateを通らずに配信され、既定では誰でも見られます。Worker全体にCloudflare Accessをかけると、アクセスを制限できます。",
                "**入力値。**価格、数量、IDは、サイトのコードがサーバー側で確かめます。",
                "**スクリプトとライブラリ。**CSPは、サイト自身のスクリプトを、中に含まれるライブラリも含めて許可します。",
                "**Cloudflareアカウント。**デプロイの権限、Cloudflare Accessのポリシー、ファイアウォールのルールは、Cloudflareで設定します。",
            ],
            tests_title: "テストとセキュリティレビュー",
            tests: "これらの仕組みはHermetのテストの対象で、テストは[CIで実行](https://github.com/toshi-kuji/hermet/actions/workflows/ci.yml)しています。",
            reviews: "Hermetの開発では、自動テストとあわせて、AIを使ったセキュリティレビューも行っています。",
            report_title: "脆弱性の報告",
            report: "非公開で報告する方法、サポート対象のバージョン、セキュリティレビューの現状は、[SECURITY.md](https://github.com/toshi-kuji/hermet/blob/main/SECURITY.md)（英語）をご覧ください。",
        },
    }
}

pub async fn load(ctx: context::BundledPage<Lang>) -> Result<Option<Security>> {
    let lang = ctx.locale();
    let text = text(lang);
    Ok(Some(Security {
        font_preload: FontPreload::markup(),
        header: SiteHeader::markup(lang, "/security"),
        path: ctx.url().as_str().to_string(),
        og_locale: lang.og_locale(),
        og_image: lang.og_image(),
        og_alt: lang.og_alt(),
        title: lang.pick("Security · Hermet", "セキュリティ · Hermet"),
        description: text.intro,
        heading: text.title,
        intro: text.intro,
        mechanisms_title: text.mechanisms_title,
        mechanisms: Markup::each(text.mechanisms.into_iter().map(|(id, title, words, more)| {
            Mechanism {
                id,
                title,
                text: inline(lang, words),
                more: text::more(lang, more),
            }
        })),
        application_title: text.application_title,
        application: text.application,
        points: text::list(lang, &text.points),
        tests_title: text.tests_title,
        tests: inline(lang, text.tests),
        reviews: text.reviews,
        report_title: text.report_title,
        report: inline(lang, text.report),
        foot: lang.pick(
            "Hermet: Security · The sources are the README and samples of ",
            "Hermet: セキュリティ · ",
        ),
        foot_end: lang.pick(".", "のREADMEとサンプルをもとに書いています。"),
    }))
}
