//! The questions of the Q&A and their answers, in both languages side by side. The page is made from this list: the links
//! at the top, the headings and their `id`s. A text can have `code`, `**strong**` and `[a link](/path)` in it
//! (`components::text`).

use crate::components::text::Block::{self, List, P};

/// A heading of the page, with its questions.
pub struct Group {
    pub en: &'static str,
    pub ja: &'static str,
    pub questions: &'static [Question],
}

/// `id` is the question's place in the page (`/faq#fit`), the same in both languages.
pub struct Question {
    pub id: &'static str,
    pub en: Text,
    pub ja: Text,
}

#[derive(Clone, Copy)]
pub struct Text {
    pub question: &'static str,
    pub answer: &'static [Block],
    /// Where to read more: links, or nothing
    pub more: &'static str,
}

pub const GROUPS: &[Group] = &[
    Group {
        en: "What Hermet is for",
        ja: "Hermetが向いているもの",
        questions: &[
            Question {
                id: "fit",
                en: Text {
                    question: "What kind of site is Hermet for?",
                    answer: &[
                        P("A site whose pages hold text that is the same for everyone and parts that differ per person: a product description and a cart, an article and a logged-in name."),
                        P("On a product page, the description is shared HTML and is cached. The cart is a Server Island: it is rendered for the person who asked and arrives in the same response. The text arrives fast, and the cart stays out of the shared cache."),
                    ],
                    more: "[What Hermet is](/guide/what)",
                },
                ja: Text {
                    question: "Hermetは、どんなサイトに向いていますか？",
                    answer: &[
                        P("全員に共通の内容と、ユーザーごとの情報を、同じページに表示するサイトに向いています。たとえば、商品の説明とカート、記事とログイン中のユーザーの名前です。"),
                        P("商品ページなら、説明文は共有HTMLとしてキャッシュされます。カートはServer Islandです。リクエストした人のために描画され、同じレスポンスで届きます。文章は速く届き、カートは共有キャッシュに入りません。"),
                    ],
                    more: "[Hermetとは](/guide/what)",
                },
            },
            Question {
                id: "workers-only",
                en: Text {
                    question: "Why does Hermet run only on Cloudflare Workers?",
                    answer: &[
                        P("Hermet is built on the cache of Workers. With one place to run, the code that checks who is asking (the Gate) can sit in front of the cache."),
                        P("That makes three things simple: sending a visitor who is not logged in to the login page on the server, sharing one cached copy of a members-only page among all members, and adding the parts per person without a second request."),
                        P("The cost is that a Hermet site does not run anywhere else. Hermet has no layer that hides the differences between hosts."),
                    ],
                    more: "[How it works](/guide/how)",
                },
                ja: Text {
                    question: "なぜCloudflare Workersでしか動かないのですか？",
                    answer: &[
                        P("Hermetは、Workersのキャッシュを土台にしています。動く場所を1つに絞ったことで、誰からのリクエストかを確かめるコード（Gate）を、キャッシュの手前に置けます。"),
                        P("これにより、3つのことが簡単になります。ログインしていない訪問者をサーバー側でログインページへ送ること、会員限定ページのキャッシュ1つを会員全員で共有すること、そして、人によって変わる部分を2回目のリクエストなしで加えることです。"),
                        P("その代わり、Hermetのサイトはほかの場所では動きません。ホスティング先の違いを吸収する層は、Hermetにはありません。"),
                    ],
                    more: "[Hermetの仕組み](/guide/how)",
                },
            },
            Question {
                id: "rust",
                en: Text {
                    question: "Why Rust?",
                    answer: &[
                        P("Hermet is built specifically for Cloudflare Workers. Rust is one of the languages Cloudflare officially supports for Workers, and Cloudflare maintains its own Rust SDK, workers-rs. This was a major reason we chose Rust."),
                        P("Rust's type system also fits Hermet's design well. For example, trying to access a visitor's session from a shared page's `load` or referring to a nonexistent field in an HTML template results in a compile-time error."),
                        P("One trade-off is the time it takes to learn Rust if you're new to it."),
                    ],
                    more: "",
                },
                ja: Text {
                    question: "なぜRustなのですか？",
                    answer: &[
                        P("HermetはCloudflare Workers専用のフレームワークです。RustはCloudflareがWorkersで公式にサポートする言語の1つで、Rust SDKのworkers-rsもCloudflare自身が開発しています。これがRustを選んだ大きな理由です。"),
                        P("Rustの型システムは、Hermetの設計にもよく合っています。たとえば、共有ページの`load`から訪問者のセッションを読み取ろうとしたり、HTMLテンプレートから存在しないフィールドを参照したりすると、コンパイルエラーになります。"),
                        P("一方で、Rustに馴染みのない開発者には、学習コストがかかります。"),
                    ],
                    more: "",
                },
            },
            Question {
                id: "framework",
                en: Text {
                    question: "Why use a framework when workers-rs is already available?",
                    answer: &[
                        P("Sometimes workers-rs is enough on its own. For example, you can build a small API or a webhook receiver with workers-rs alone. Hermet itself is built on workers-rs."),
                        P("A website with login and forms also needs things like HTML templates, session management, checks on where a form was sent from, and cache control. You can write these yourself or combine other crates."),
                        P("However, even when each part works correctly, combining them in the wrong way can cause problems. For example, HTML that contains one visitor's information could be cached and returned to another visitor."),
                        P("As a framework, Hermet makes these problems less likely by design. It manages the entire flow from receiving a request to returning HTML, so the code that renders a shared page never receives the visitor's session. If a page has no cache setting, the build fails."),
                        P("The trade-off is that you need to learn concepts specific to Hermet, such as the Gate and Server Islands."),
                    ],
                    more: "",
                },
                ja: Text {
                    question: "workers-rsがあるのに、なぜフレームワークが必要なのですか？",
                    answer: &[
                        P("workers-rsだけで十分な場合もあります。たとえば、小さなAPIやWebhookの受信だけなら、workers-rsだけで作れます。Hermetも、workers-rsの上に作られています。"),
                        P("ログインやフォームのあるWebサイトでは、HTMLテンプレート、セッション管理、フォームの送信元の確認、キャッシュの制御なども必要になります。これらは、自分で書いたり、ほかのクレートを組み合わせたりしても実現できます。"),
                        P("ただし、それぞれの機能が正しく動いていても、組み合わせ方によっては問題が起きます。たとえば、ある訪問者の情報を含むHTMLをキャッシュして、別の訪問者に返してしまうかもしれません。"),
                        P("Hermetは、フレームワークとしてアプリケーションの構造を定めることで、こうした問題を起きにくくしています。リクエストを受け取ってからHTMLを返すまでの流れをフレームワークが管理することで、共有ページを描画するコードには訪問者のセッションが渡りません。キャッシュの設定を書き忘れたページがあれば、ビルドが止まります。"),
                        P("その代わり、GateやServer Islandなど、Hermet固有の考え方を覚える必要があります。"),
                    ],
                    more: "",
                },
            },
            Question {
                id: "rust-v8",
                en: Text {
                    question: "Can Rust still be fast if Cloudflare Workers runs on V8?",
                    answer: &[
                        P("Yes. V8 supports both JavaScript and WebAssembly. Rust compiles to WebAssembly, which V8 then compiles to machine code. Computationally intensive tasks can benefit from Rust's performance."),
                        P("However, Rust is not always faster than JavaScript. Passing data between JavaScript and WebAssembly when calling Workers APIs adds some overhead. Rust also cannot reduce the time spent waiting for a database or a network response."),
                        P("Many of Rust's benefits also come at compile time. For example, passing an unchecked string to `href` in a Hermet template is a compile-time error."),
                    ],
                    more: "",
                },
                ja: Text {
                    question: "WorkersはV8で動くのに、Rustの速さを活かせるのですか？",
                    answer: &[
                        P("はい。V8はJavaScriptとWebAssemblyの両方を実行できます。RustのコードはWebAssemblyにコンパイルされ、V8がさらにマシンコードにコンパイルします。計算量の多い処理では、Rustの性能を活かせる場合があります。"),
                        P("ただし、JavaScriptより速くなるとは限りません。WorkersのAPIを呼び出す際には、JavaScriptとWebAssemblyの間でデータを受け渡すコストもかかります。また、データベースやネットワークの応答を待つ時間は、Rustを使っても短くなりません。"),
                        P("Rustの利点の多くは、WebAssemblyになる前にも得られます。たとえば、Hermetのテンプレートの`href`にURLとして検証されていない文字列を渡すと、コンパイルエラーになります。"),
                    ],
                    more: "",
                },
            },
            Question {
                id: "javascript",
                en: Text {
                    question: "Does Hermet replace JavaScript?",
                    answer: &[
                        P("No. Rust runs on the server (the Worker), and the browser receives HTML. A part that has to run in the browser, such as a button that changes a quantity, is a Client Island: a small Custom Element written in JavaScript."),
                        P("What Hermet reduces is the state kept in the browser. There is no hydration and no client-side store. On a site with Server Islands, Hermet adds about 1 KB of inline JavaScript, which puts each one in its place. A `load` attribute on a Client Island and a declared Service Worker each add a small inline script of their own."),
                    ],
                    more: "[Where state lives](/guide/state), [Client Islands](/guide/client)",
                },
                ja: Text {
                    question: "HermetはJavaScriptの代わりになりますか？",
                    answer: &[
                        P("いいえ。Rustが動くのはサーバー（Worker）で、ブラウザが受け取るのはHTMLです。数量を変えるボタンのように、ブラウザで動かす必要がある部分はClient Islandにします。JavaScriptで書く、小さなカスタム要素です。"),
                        P("Hermetが減らすのは、ブラウザに持たせる状態です。ハイドレーションも、クライアント側のストアもありません。Server Islandを使うサイトでは、それぞれを所定の位置に置くために、約1KBのインラインJavaScriptをHermetが加えます。Client Islandの`load`属性と、宣言したService Workerも、それぞれ小さなインラインスクリプトを加えます。"),
                    ],
                    more: "[状態の置き場所](/guide/state)、[Client Island](/guide/client)",
                },
            },
            Question {
                id: "wasm",
                en: Text {
                    question: "Does Hermet send WebAssembly to the browser?",
                    answer: &[
                        P("No. Rust is compiled to WebAssembly for the Worker, and it runs only there. A page is HTML, and the browser receives no WebAssembly and does no hydration."),
                        P("The parts per person are made on the server too: a Server Island is HTML, streamed after the cached shared HTML in the same response."),
                    ],
                    more: "[What Hermet is](/guide/what)",
                },
                ja: Text {
                    question: "ブラウザにWebAssemblyを送りますか？",
                    answer: &[
                        P("いいえ。RustはWorker用のWebAssemblyにコンパイルされ、Workerの中だけで動きます。ページはHTMLです。ブラウザはWebAssemblyを受け取らず、ハイドレーションもしません。"),
                        P("人によって変わる部分も、サーバーで作ります。Server IslandはHTMLで、キャッシュされた共有HTMLに続けて、同じレスポンスでストリーミングされます。"),
                    ],
                    more: "[Hermetとは](/guide/what)",
                },
            },
            Question {
                id: "production",
                en: Text {
                    question: "Can I use Hermet in production?",
                    answer: &[
                        P("Hermet is under active development and its API will change. Before deploying to production, review the safeguards and limits in the README against your site's requirements."),
                        P("Only the latest release receives fixes."),
                    ],
                    more: "[What will change](/guide/changes)",
                },
                ja: Text {
                    question: "本番環境で使えますか？",
                    answer: &[
                        P("Hermetは活発に開発中で、APIは今後変わります。本番環境へデプロイする前に、READMEにある安全のための仕組みと制限を、サイトの要件と照らし合わせて確認してください。"),
                        P("修正が入るのは、最新のリリースだけです。"),
                    ],
                    more: "[今後変わること](/guide/changes)",
                },
            },
            Question {
                id: "name",
                en: Text {
                    question: "Where does the name come from?",
                    answer: &[
                        P("From two words. **Hermetic**: what is made for one person is sealed off from the shared cache. **Hermit crab**: one shell that everyone shares, the cached HTML, with what is personal living inside it, the Server Islands."),
                    ],
                    more: "[What Hermet is](/guide/what)",
                },
                ja: Text {
                    question: "名前の由来は何ですか？",
                    answer: &[
                        P("2つの言葉に由来します。1つは**{en:Hermetic}**（密閉された）。ある人のために作ったものは、共有キャッシュから切り離されています。もう1つは**{en:Hermit crab}**（ヤドカリ）。全員が共有する1つの殻がキャッシュされたHTMLで、その中に住む個人のものがServer Islandです。"),
                    ],
                    more: "[Hermetとは](/guide/what)",
                },
            },
        ],
    },
    Group {
        en: "How it works",
        ja: "仕組み",
        questions: &[
            Question {
                id: "cache-safety",
                en: Text {
                    question: "Can one person's data end up in the shared cache?",
                    answer: &[
                        P("The code that renders the shared HTML (the Shared Renderer) receives no request, no cookies and no session: the Gate makes a new request from the path alone and passes that on. The parts per person are Server Islands, rendered on every request and never cached."),
                        P("What a site puts into its shared data (the D1, KV and R2 contents that everyone who may view the page may see) is the site's decision. If Hermet itself puts one person's data into shared HTML, that is a vulnerability: see [SECURITY.md](https://github.com/toshi-kuji/hermet/blob/main/SECURITY.md)."),
                    ],
                    more: "[How it works](/guide/how) and [Security](/security)",
                },
                ja: Text {
                    question: "個人のデータが共有キャッシュに入ることはありますか？",
                    answer: &[
                        P("共有HTMLを描画するコード（Shared Renderer）は、元のリクエストもCookieもセッションも受け取りません。Gateがパスだけから新しいリクエストを作り、それを渡します。人によって変わる部分はServer Islandです。リクエストのたびに描画し、キャッシュしません。"),
                        P("共有データ（そのページを見られる人なら誰が見てもよい、D1、KV、R2の内容）に何を入れるかは、サイトが決めることです。Hermet自体が個人のデータを共有HTMLに入れてしまうなら、それは脆弱性です。[SECURITY.md](https://github.com/toshi-kuji/hermet/blob/main/SECURITY.md)（英語）をご覧ください。"),
                    ],
                    more: "[Hermetの仕組み](/guide/how)、[セキュリティ](/security)",
                },
            },
            Question {
                id: "query",
                en: Text {
                    question: "Can a page use the query string (`?q=…`)? How do I build search or filters?",
                    answer: &[
                        P("Yes, in the parts made per request. The shared HTML of a page does not receive it: the Gate passes only the path to the Shared Renderer, so the cached HTML is the same whatever the query. The cache does not grow with every query, and a crafted query cannot put content into it."),
                        P("There are three ways to vary content by a value the visitor chooses: put the value in the path (`/search/{q}`), let a Server Island of the page receive it (`with query(…)`), or call an `Api::get` from a Client Island."),
                    ],
                    more: "[Writing pages](/guide/pages), [Server Islands](/guide/server)",
                },
                ja: Text {
                    question: "ページでクエリ文字列（`?q=…`）を使えますか？ 検索や絞り込みはどう作りますか？",
                    answer: &[
                        P("はい。リクエストごとに作る部分で使えます。ページの共有HTMLは、クエリ文字列を受け取りません。GateがShared Rendererに渡すのはパスだけなので、クエリが何であっても、キャッシュされるHTMLは同じです。クエリの数だけキャッシュが増えることはなく、細工したクエリでキャッシュに内容を入れることもできません。"),
                        P("訪問者が選んだ値で内容を変える方法は、3つあります。値をパスに入れる（`/search/{q}`）、ページのServer Islandで受け取る（`with query(…)`）、Client Islandから`Api::get`を呼ぶ、のどれかです。"),
                    ],
                    more: "[ページを作る](/guide/pages)、[Server Island](/guide/server)",
                },
            },
            Question {
                id: "cache-update",
                en: Text {
                    question: "When does the cache change after I update an article?",
                    answer: &[
                        P("You choose per page, in the manifest. `.cache(Cache::Ttl(seconds))` states how stale the page may be. To show a change before that time is up, the form handler that changed the data purges the cached pages the change affects. A purge can take several seconds to reach every data center, so a visitor may still get the earlier HTML for a short while."),
                        P("Cloudflare limits how often a site may purge. A purge that is refused for that reason is done later only when the site declares a purge queue (`App::purge_queue`). Without one, the handler is told (`PurgeOutcome::RateLimited`) and the page stays as it was until its time is up."),
                        P("A page that may never be stale uses `.cache(Cache::None)` and is rendered every time. A page that changes only when you deploy uses `.until_deploy()`."),
                    ],
                    more: "[Writing pages](/guide/pages), [Forms and APIs](/guide/forms)",
                },
                ja: Text {
                    question: "記事を更新したら、キャッシュはいつ変わりますか？",
                    answer: &[
                        P("ページごとに、マニフェストで決めます。`.cache(Cache::Ttl(seconds))`は、どのくらい古い内容まで許すかを表します。その時間より前に変更を反映するには、データを変えたフォームのハンドラーで、影響するページのキャッシュをパージします。パージがすべてのデータセンターに届くまで数秒かかることがあり、その間は、訪問者に前のHTMLが届く場合があります。"),
                        P("Cloudflareには、パージの回数の制限があります。この制限で拒否されたパージをあとで実行するのは、サイトがパージ用のキュー（`App::purge_queue`）を宣言しているときだけです。宣言がなければ、ハンドラーに結果（`PurgeOutcome::RateLimited`）が返り、ページは期限が来るまでそのままです。"),
                        P("少しでも古いと困るページには`.cache(Cache::None)`を使い、毎回描画します。デプロイしたときだけ変わるページには`.until_deploy()`を使います。"),
                    ],
                    more: "[ページを作る](/guide/pages)、[フォームとAPI](/guide/forms)",
                },
            },
            Question {
                id: "cache-deploy",
                en: Text {
                    question: "What happens to cached pages when I deploy?",
                    answer: &[
                        P("A deploy starts from an empty Shared Renderer cache. In each data center, the first request that reaches the new version renders the page again, even if the previous version's `Cache::Ttl` entry still had time left. You do not need to purge the Shared Renderer cache to publish a template change."),
                        P("This keeps cached HTML in step with its build. Older HTML may reference CSS or JavaScript files that are no longer deployed, and the new build's Content Security Policy may block older inline styles or scripts."),
                        P("A page can choose to keep its cached HTML across deploys with `.keep_across_deploys(version)`. It is for a public page that is cached with `Cache::Ttl`. Its HTML is used after a deploy only when the new build has the same served files, Content Security Policy and templates, and the page's version, which you set, is the same. The TTL still decides how old the page may be. If the page has Server Islands, only its shared HTML is kept: the Islands run at each request in the new build."),
                    ],
                    more: "[Keeping a page across deploys](/guide/pages#keep-across-deploys)",
                },
                ja: Text {
                    question: "デプロイすると、キャッシュされたページはどうなりますか？",
                    answer: &[
                        P("デプロイした直後、Shared Rendererのキャッシュは空です。各データセンターで、新しいバージョンに最初に届いたリクエストが、ページを描画し直します。前のバージョンの`Cache::Ttl`の期限が残っていても同じです。テンプレートの変更を公開するために、Shared Rendererのキャッシュをパージする必要はありません。"),
                        P("これは、キャッシュされたHTMLとビルドの組み合わせをそろえるためです。古いHTMLは、もうデプロイされていないCSSやJavaScriptのファイルを参照しているかもしれません。古いインラインのスタイルやスクリプトを、新しいビルドのContent Security Policyがブロックすることもあります。"),
                        P("`.keep_across_deploys(version)`を付けると、デプロイをまたいでキャッシュを残せます。`Cache::Ttl`でキャッシュする公開ページのための機能です。デプロイ後に前のHTMLを使うのは、配信するファイル、Content Security Policy、テンプレートが新しいビルドでも同じで、自分で決めるページのバージョンも同じときだけです。どのくらい古い内容まで許すかは、変わらずTTLで決まります。Server Islandがあるページで残るのは共有HTMLだけで、Islandは新しいビルドでリクエストのたびに動きます。"),
                    ],
                    more: "[デプロイをまたいでページを保存する](/guide/pages#keep-across-deploys)",
                },
            },
            Question {
                id: "island-failure",
                en: Text {
                    question: "What happens when a Server Island is slow or fails?",
                    answer: &[
                        P("The shared HTML and the other Islands arrive as usual. An Island that returns an error or does not finish in time shows \"Could not load.\" in its place. The limit is 5 seconds by default, and you can change it for the whole app."),
                        P("If the cart cannot be read, the product description can still be read."),
                    ],
                    more: "[Server Islands](/guide/server)",
                },
                ja: Text {
                    question: "Server Islandが遅いときや失敗したときは、どうなりますか？",
                    answer: &[
                        P("共有HTMLとほかのIslandは、いつもどおり届きます。エラーを返したIslandや、時間内に終わらなかったIslandの場所には、「{en:Could not load.}」と表示されます。制限時間は、既定では5秒で、アプリ全体の設定として変えられます。"),
                        P("カートを読み込めないときも、商品の説明は読めます。"),
                    ],
                    more: "[Server Island](/guide/server)",
                },
            },
            Question {
                id: "astro",
                en: Text {
                    question: "How is this different from Astro's server islands?",
                    answer: &[
                        P("The idea is close. In Astro, the page is first shown with fallback content, and after it loads, the browser makes a separate request for each island ([Astro's Server Islands guide](https://docs.astro.build/en/guides/server-islands/))."),
                        P("In Hermet, the server sends the shared HTML first and then streams the Server Islands in the same response. The browser makes no second request."),
                    ],
                    more: "",
                },
                ja: Text {
                    question: "AstroのServer Islandsとは何が違いますか？",
                    answer: &[
                        P("考え方は近いです。Astroでは、まずフォールバックの内容でページを表示し、読み込みのあとで、ブラウザがIslandごとに別のリクエストを送ります（[AstroのServer Islandsのガイド](https://docs.astro.build/en/guides/server-islands/)、英語）。"),
                        P("Hermetでは、サーバーが共有HTMLを先に送り、続けて同じレスポンスでServer Islandをストリーミングします。ブラウザは2回目のリクエストを送りません。"),
                    ],
                    more: "",
                },
            },
            Question {
                id: "routes",
                en: Text {
                    question: "Why are routes not taken from the folder structure, as in many frameworks?",
                    answer: &[
                        P("In Hermet, writing a route also decides who may share that page's HTML. The manifest (`src/manifest.rs`) holds, in one place and beside the URL, the kind of entry point (page, form, API), the cache setting (`.cache(…)`; a page without one stops the build), whether the page is for members only (`only_for`), and whether it is generated at build time (`.prerender()`). The place of a file cannot say these."),
                        P("Because they are in one place, Hermet can check them together, when the site is compiled, at static generation, or when the Worker starts: two routes of the same shape, reserved paths such as `/assets/`, a route at the URL of a file in `public/`, static generation of a page with a Server Island, and the arguments of `load` against the member types. Middleware cannot return a body, so no content leaves without going through the manifest. The list of generated pages and `sitemap.xml` come from the manifest too."),
                        P("The order between routes that match the same path is a written rule, not a naming convention: `/docs/search` wins over `/docs/{slug}`."),
                        P("A page's Rust and HTML are in `src/pages/`, but the URL does not come from the file name. Moving a file does not change a URL; one line of the manifest does."),
                    ],
                    more: "[Writing pages](/guide/pages)",
                },
                ja: Text {
                    question: "多くのフレームワークのように、フォルダ構成からルートを決めないのはなぜですか？",
                    answer: &[
                        P("Hermetでは、ルートを書くことが、そのページのHTMLを誰と共有してよいかを決めることでもあるからです。マニフェスト（`src/manifest.rs`）では、URLのすぐ横に、ルートの種類（ページ、フォーム、API）、キャッシュの設定（`.cache(…)`。書かれていないページがあるとビルドが止まります）、会員限定かどうか（`only_for`）、ビルド時に生成するかどうか（`.prerender()`）を、まとめて書きます。ファイルの置き場所では、これらを表せません。"),
                        P("1か所にまとまっているので、サイトのコンパイル時、プリレンダリングのとき、またはWorkerの起動時に、Hermetがまとめて確かめられます。たとえば、同じ形のルートが2つないか、`/assets/`のような予約済みのパスを使っていないか、`public/`のファイルとURLが重なっていないか、Server Islandのあるページをプリレンダリングしようとしていないか、`load`の引数が会員の種類と合っているか、です。ミドルウェアは本文を返せないので、マニフェストを通らずに内容が外へ出ることはありません。生成するページの一覧と`sitemap.xml`も、マニフェストから作ります。"),
                        P("同じパスに複数のルートが当てはまるときの優先順位は、名前の付け方の慣習ではなく、明文化した規則で決まります。`/docs/search`は`/docs/{slug}`より優先されます。"),
                        P("ページのRustとHTMLは`src/pages/`にありますが、URLはファイル名から決まりません。ファイルを移動してもURLは変わらず、マニフェストの1行を変えるとURLが変わります。"),
                    ],
                    more: "[ページを作る](/guide/pages)",
                },
            },
            Question {
                id: "template-bind",
                en: Text {
                    question: "Why do I write `hermet::template!(HomeView, \"pages/home.html\")`? Could Hermet not find the file by its name?",
                    answer: &[
                        P("The line says which Rust type fills which HTML file, and neither name decides the other. One `.rs` can bind several HTML files, so a small part needs no `.rs` of its own: its type is in the file of the page that uses it."),
                        P("The line is also where the template is read. When the site is compiled, it turns the HTML into fixed pieces and references to the type's fields. A `{field}` the type does not have, or a string where `href` needs a `Url`, is an error at that line, and no template engine is sent in the Worker."),
                        P("A page with a Server Island wires it on the same line: `islands { \"cart\": cart::render }`."),
                        P("A page with no template fields and no Server Island placeholder can use `hermet::html!`: it needs neither the line nor a type, and the manifest names the file (`hermet::html!(\"pages/about.html\")`). A page with no `{field}` that has a `data-island` placeholder still needs `hermet::template!`, to wire the Island. See [the question on a page that is only an HTML file](#html-file)."),
                    ],
                    more: "[Writing a component](/guide/components), [Writing pages](/guide/pages), [Why a part that only fills values has no `.rs` of its own](/guide/parts#why)",
                },
                ja: Text {
                    question: "なぜ`hermet::template!(HomeView, \"pages/home.html\")`と書くのですか？ 名前からファイルを探せないのですか？",
                    answer: &[
                        P("この行は、どのRustの型がどのHTMLファイルに値を入れるかを表します。一方の名前から、もう一方が決まることはありません。1つの`.rs`で複数のHTMLファイルを結び付けられるので、小さなパーツに専用の`.rs`は要りません。パーツの型は、それを使うページのファイルに書きます。"),
                        P("テンプレートを読み込むのも、この行です。サイトのコンパイル時に、HTMLを、変わらない部分と、型のフィールドへの参照とに変換します。型にない`{field}`を書いたり、`Url`が必要な`href`に文字列を入れたりすると、この行でエラーになります。Workerにテンプレートエンジンは入りません。"),
                        P("Server Islandのあるページでは、同じ行でIslandも結び付けます（`islands { \"cart\": cart::render }`）。"),
                        P("テンプレートのフィールドもServer Islandのプレースホルダーもないページでは、`hermet::html!`を使えます。この行も型も要らず、マニフェストでファイルを指定します（`hermet::html!(\"pages/about.html\")`）。`{field}`がなくても、`data-island`のプレースホルダーがあるページでは、Islandを結び付けるために`hermet::template!`が必要です。[HTMLファイルだけのページについての質問](#html-file)もご覧ください。"),
                    ],
                    more: "[コンポーネントを作る](/guide/components)、[ページを作る](/guide/pages)、[値を入れるだけのパーツに専用の`.rs`を作らない理由](/guide/parts#why)",
                },
            },
            Question {
                id: "form-and-api",
                en: Text {
                    question: "Why are a form and a POST API declared separately?",
                    answer: &[
                        P("Both receive a POST, but the answer goes to a different place. The browser shows the answer to an HTML form (`Form::at`). On success, a form redirects the browser to the next page. If validation fails, the handler can show the form again with the submitted values and an explanation. JavaScript on the page reads the answer of an `Api::post`, so its handler returns JSON."),
                        P("With two declarations, the manifest says which one a route is, and the compiler checks the handler against it: a form's handler that returns JSON does not compile. Because a form that succeeds answers with a redirect, a reload does not send it again. An HTML form also works without JavaScript. `.limit(…)` works the same on both."),
                        P("An API for programs outside the browser has a declaration of its own, `ProgramApi::at`, for another reason: how the caller is known. Forms and `Api::post` are for pages on the site. Both check the request's origin and can use a session cookie when one is present. A `ProgramApi` route has no browser session, so it declares who may call it, usually by a token, and it refuses a request from a browser."),
                    ],
                    more: "[Forms and APIs](/guide/forms), [An API for programs outside the browser](/guide/forms#program-api)",
                },
                ja: Text {
                    question: "フォームとPOSTのAPIを、別々に宣言するのはなぜですか？",
                    answer: &[
                        P("どちらもPOSTを受け取りますが、応答の行き先が違います。HTMLのフォーム（`Form::at`）への応答は、ブラウザが画面に表示します。成功したら、ブラウザを次のページへリダイレクトします。入力の検証に失敗したら、送信された値と説明を付けて、ハンドラーがフォームをもう一度表示できます。`Api::post`の応答は、ページのJavaScriptが読みます。そのため、ハンドラーはJSONを返します。"),
                        P("別々に宣言することで、どちらのルートかがマニフェストで分かり、ハンドラーがそれに合っているかをコンパイラがチェックします。JSONを返すフォームのハンドラーは、コンパイルが通りません。フォームは成功するとリダイレクトを返すので、再読み込みしても再送信されません。また、HTMLのフォームはJavaScriptがなくても動きます。`.limit(…)`の働きは、どちらも同じです。"),
                        P("ブラウザ以外のプログラム向けのAPIには、専用の宣言`ProgramApi::at`があります。こちらを分けている理由は別で、呼び出し元の確かめ方が違うからです。フォームと`Api::post`は、サイトのページから使うものです。どちらもリクエストのオリジンを確かめ、セッションCookieがあれば使えます。`ProgramApi`のルートにはブラウザのセッションがないので、誰が呼び出せるかを、多くの場合はトークンで宣言します。ブラウザからのリクエストは拒否します。"),
                    ],
                    more: "[フォームとAPI](/guide/forms)、[ブラウザ以外のプログラム向けのAPI](/guide/forms#program-api)",
                },
            },
            Question {
                id: "cloudflare-rs",
                en: Text {
                    question: "Why is the configuration in `cloudflare.rs` and not in `wrangler.toml`?",
                    answer: &[
                        P("Cloudflare is moving to configuration written as code (`cloudflare.config.ts` of the Cloudflare CLI), and `cloudflare.rs` follows that shape: the same settings, in the same places, under the same names in Rust's spelling. Someone who has read Cloudflare's documentation finds each setting where it says. What is sent to Cloudflare is the same either way."),
                        P("It is Rust and not TypeScript because the site is Rust: the configuration does not need Node.js."),
                        P("Being code, it can also be checked by the build. Bindings such as D1, KV, R2, email and Rate Limiting are named by typed constants, so passing a KV binding to the name of a D1 database does not compile. Cloudflare generates TypeScript types from its configuration for the same purpose."),
                    ],
                    more: "[Deploying](/guide/deploy)",
                },
                ja: Text {
                    question: "設定を`wrangler.toml`ではなく`cloudflare.rs`に書くのはなぜですか？",
                    answer: &[
                        P("Cloudflareは、設定をコードで書く形（Cloudflare CLIの`cloudflare.config.ts`）へ移りつつあり、`cloudflare.rs`もその形に合わせています。同じ設定が、同じ場所に、同じ名前（表記はRustの書き方）で並びます。Cloudflareのドキュメントを読んだことがあれば、どの設定も、ドキュメントのとおりの場所にあります。Cloudflareに送る内容は、どちらでも同じです。"),
                        P("TypeScriptではなくRustなのは、サイトがRustだからです。設定のためにNode.jsを用意する必要がありません。"),
                        P("コードなので、ビルドで確かめることもできます。D1、KV、R2、メール、Rate Limitingなどのバインディングは、型の付いた定数で名前を付けます。D1データベースの名前にKVのバインディングを渡すと、コンパイルが通りません。Cloudflareが設定からTypeScriptの型を生成するのも、同じ目的です。"),
                    ],
                    more: "[デプロイ](/guide/deploy)",
                },
            },
            Question {
                id: "no-if-for",
                en: Text {
                    question: "Why can a template not use `if` or `for`?",
                    answer: &[
                        P("A template only fills in values. Which parts a page shows, and how many, is decided in Rust, which already has `match`, `if / else` and iterators, checked by the compiler; templates do not repeat them in a syntax of their own."),
                        P("What you would write with them has a form in Rust:"),
                        List(&[
                        "**A list** is `Markup::each` over the items: a `Vec`, an iterator or an `Option`. Each item is a component, and the template has one field for the whole list.",
                        "**A part shown only when there is one** is a list of none or one: `Markup::each` over an `Option`.",
                        "**One of two components** is an `if` in Rust with `Markup::of` on each side, so the template has one field whichever is shown.",
                    ]),
                    ],
                    more: "[A list: `Markup::each`](/guide/components#each), [Choosing one of two components](/guide/components#of)",
                },
                ja: Text {
                    question: "テンプレートで`if`や`for`を使えないのはなぜですか？",
                    answer: &[
                        P("テンプレートの役割は、値を入れることだけです。どのパーツをいくつ表示するかは、Rustで決めます。Rustには`match`、`if / else`、イテレーターがすでにあり、コンパイラが確かめてくれます。同じものを、テンプレート独自の構文で重ねて用意することはしません。"),
                        P("`if`や`for`で書きたいことは、Rustでは次のように書きます。"),
                        List(&[
                        "**一覧**には、`Vec`、イテレーター、`Option`などの項目に`Markup::each`を使います。各項目がコンポーネントで、テンプレートのフィールドは一覧全体で1つです。",
                        "**あるときだけ表示するパーツ**は、0個か1個の一覧です。`Option`に`Markup::each`を使います。",
                        "**2つのコンポーネントのどちらか**を表示するには、Rustの`if`で分け、それぞれで`Markup::of`を使います。どちらを表示しても、テンプレートのフィールドは1つです。",
                    ]),
                    ],
                    more: "[一覧: `Markup::each`](/guide/components#each)、[2つのコンポーネントから選ぶ](/guide/components#of)",
                },
            },
            Question {
                id: "no-orm",
                en: Text {
                    question: "Why is there no ORM?",
                    answer: &[
                        P("For the database you write SQL as it is. Changes to D1 tables are kept as migration files, and `hermet d1 migrate --check` tells whether a file has not been applied yet."),
                    ],
                    more: "[Deploying](/guide/deploy)",
                },
                ja: Text {
                    question: "ORMがないのはなぜですか？",
                    answer: &[
                        P("データベースには、SQLをそのまま書きます。D1のテーブルの変更はマイグレーションファイルとして残し、まだ適用していないファイルがあるかどうかは`hermet d1 migrate --check`で分かります。"),
                    ],
                    more: "[デプロイ](/guide/deploy)",
                },
            },
            Question {
                id: "css",
                en: Text {
                    question: "How does CSS work? Is it scoped?",
                    answer: &[
                        P("Yes. Write a `<style>` in the HTML file of a component or a page, with plain class names, and that CSS is scoped to the file. You write nothing to ask for it. The build renames the classes per file (`title` becomes `title_1a2b3c`), in the CSS and in the `class` attributes, so `.title` in two files is two classes. What is scoped is the class names; it is not the isolation of Shadow DOM."),
                        P("CSS for the whole site goes in `src/global.css`: rules for elements, color variables, a class that several files use. The build merges everything into one stylesheet, in layers, so when normal declarations (without `!important`) set the same property on the same element, a component's wins over `global.css` and a page's wins over a component's, whatever the selectors are."),
                        P("A file's CSS is a subset of CSS: the first part of each selector has a class of that file, and a state is an attribute (`[data-open]`), not a class added from JavaScript. The build stops on what it cannot check."),
                    ],
                    more: "[Styles (CSS)](/guide/styles)",
                },
                ja: Text {
                    question: "CSSはどう書きますか？ スコープはありますか？",
                    answer: &[
                        P("はい、あります。コンポーネントやページのHTMLファイルに`<style>`を書き、クラス名は普通に付けます。そのCSSのスコープは、そのファイルの中です。スコープのための指定は要りません。ビルドが、CSSと`class`属性の両方で、クラス名をファイルごとに変えます（`title`は`title_1a2b3c`になります）。2つのファイルに`.title`があれば、別々のクラスです。スコープがあるのはクラス名で、Shadow DOMのような分離ではありません。"),
                        P("サイト全体のCSSは`src/global.css`に書きます。要素へのルール、色の変数、複数のファイルで使うクラスなどです。ビルドはすべてを1つのスタイルシートにまとめ、レイヤーに分けます。通常の宣言（`!important`のないもの）が同じ要素の同じプロパティを指定しているときは、セレクターの書き方に関係なく、コンポーネントのCSSが`global.css`より優先され、ページのCSSがコンポーネントより優先されます。"),
                        P("ページやコンポーネントで使えるCSSの構文には制限があります。セレクターの先頭の部分にはそのファイルのクラスを含め、状態は、JavaScriptから加えるクラスではなく属性（`[data-open]`）で表します。確かめられない書き方があると、ビルドが止まります。"),
                    ],
                    more: "[スタイル（CSS）](/guide/styles)",
                },
            },
            Question {
                id: "assets-public",
                en: Text {
                    question: "Which files go in `assets/`, and which in `public/`?",
                    answer: &[
                        P("Images and fonts that the site's own pages use go in `assets/`. A file there is published only when the site names it, with `hermet::asset_url!` in Rust or `url(\"…\")` in CSS. Its URL has a hash of the contents, so browsers keep it for a year, and a changed file gets a new URL."),
                        P("Files whose URL someone else decides go in `public/`: `/favicon.ico`, `/robots.txt`, an image for `og:image`. Every file there is published under its own name, whether the site names it or not."),
                        P("Files of either folder are served without the Gate. Do not publish an image that only members may see from them."),
                        P("Older sites have `static/` in place of `assets/`. It works until 1.0.0. When a site has both, `static/` is used and `assets/` is not."),
                    ],
                    more: "[Static files and static generation](/guide/static)",
                },
                ja: Text {
                    question: "`assets/`と`public/`は、どう使い分けますか？",
                    answer: &[
                        P("サイトのページで使う画像とフォントは、`assets/`に置きます。公開されるのは、Rustの`hermet::asset_url!`かCSSの`url(\"…\")`で参照したファイルだけです。URLには内容のハッシュが付きます。ブラウザは1年間保存でき、ファイルを変えると新しいURLになります。"),
                        P("`/favicon.ico`、`/robots.txt`、`og:image`の画像のように、URLがサイトの外で決まるファイルは、`public/`に置きます。サイトから参照していなくても、すべてのファイルが元の名前で公開されます。"),
                        P("どちらのフォルダのファイルも、Gateを通らずに配信されます。会員だけに見せる画像を、ここから公開しないでください。"),
                        P("以前に作ったサイトでは、`assets/`の代わりに`static/`を使っています。`static/`は1.0.0まで使えます。両方あるサイトでは、`static/`が使われ、`assets/`は使われません。"),
                    ],
                    more: "[静的ファイルとプリレンダリング](/guide/static)",
                },
            },
            Question {
                id: "strict-build",
                en: Text {
                    question: "Why is the build so strict?",
                    answer: &[
                        P("To stop mistakes in the build and not in review. The build checks templates against their Rust types, refuses inline event handlers such as `onclick` and a `<script>` inside a page, refuses the APIs that make HTML from a string (`innerHTML` and the like) in a Client Island's JavaScript, and writes the Content-Security-Policy and its hashes itself."),
                        P("This holds whoever writes the code: a person new to the site, or an AI agent."),
                    ],
                    more: "[Troubleshooting](/guide/trouble)",
                },
                ja: Text {
                    question: "ビルドのチェックが厳しいのはなぜですか？",
                    answer: &[
                        P("ミスを、レビューではなくビルドで止めるためです。ビルドは、テンプレートをRustの型と照らし合わせます。`onclick`のようなインラインのイベントハンドラーや、ページの中の`<script>`は受け付けません。Client IslandのJavaScriptでは、文字列からHTMLを作るAPI（`innerHTML`など）も受け付けません。Content-Security-Policyとそのハッシュは、ビルドが書きます。"),
                        P("サイトに参加したばかりの人が書いても、AIエージェントが書いても、チェックは同じです。"),
                    ],
                    more: "[困ったときは](/guide/trouble)",
                },
            },
            Question {
                id: "html-file",
                en: Text {
                    question: "Why is a page that is only an HTML file rendered by the build, and not copied as it is?",
                    answer: &[
                        P("Because the build still has work on it. A page can be one HTML file, named in the manifest (`hermet::html!(\"pages/about.html\")`), with no value to fill in. The build still puts the tags that load the site's CSS and JS where `{hermet:head}` is, scopes the classes of the file's `<style>`, writes the page's Content-Security-Policy to its headers, and runs the checks every template gets."),
                        P("That is also why `public/` does not take an HTML file: no page is served that these did not pass."),
                    ],
                    more: "[Writing pages](/guide/pages#html-page)",
                },
                ja: Text {
                    question: "HTMLファイルだけのページを、そのままコピーせずにビルドで描画するのはなぜですか？",
                    answer: &[
                        P("静的なHTMLでも、CSSのスコープ設定やCSPの生成が必要だからです。マニフェストで指定すれば（`hermet::html!(\"pages/about.html\")`）、値を入れる場所のないHTMLファイル1つでもページになります。その場合もビルドは、サイトのCSSとJSを読み込むタグを`{hermet:head}`の位置に入れ、ファイルの`<style>`のクラスにスコープを付け、ページのContent-Security-Policyをヘッダーに書き、すべてのテンプレートと同じチェックをします。"),
                        P("`public/`にHTMLファイルを置けないのも、このためです。これらを通っていないページは配信しません。"),
                    ],
                    more: "[ページを作る](/guide/pages#html-page)",
                },
            },
            Question {
                id: "canonical",
                en: Text {
                    question: "Does Hermet write canonical URLs and a sitemap?",
                    answer: &[
                        P("Yes, once the site's public origin is declared in `cloudflare.rs` (`public_origin`). Hermet then writes `<link rel=\"canonical\">` on the pages, and `sitemap.xml` from the list of generated pages. The `load` of shared HTML does not receive the query string, so the canonical URL is the origin and the path."),
                        P("A members-only page (`only_for`), a page with `cloudflare_access`, an error page, and the page a form shows again after input it did not accept get no canonical URL. A page can name another URL, or none (`Page::canonical`). `sitemap.xml` lists the generated pages whose canonical URL is their own address."),
                        P("Without the declaration, Hermet writes neither."),
                    ],
                    more: "[Deploying](/guide/deploy)",
                },
                ja: Text {
                    question: "Hermetは正規URL（canonical URL）とサイトマップを自動生成しますか？",
                    answer: &[
                        P("はい。サイトの公開オリジン（`public_origin`）を`cloudflare.rs`で宣言すると、ページに`<link rel=\"canonical\">`を書き、生成したページの一覧から`sitemap.xml`を作ります。共有HTMLの`load`はクエリ文字列を受け取らないので、正規URLはオリジンとパスだけになります。"),
                        P("会員限定のページ（`only_for`）、`cloudflare_access`を付けたページ、エラーページ、受け付けられない入力のあとにフォームがもう一度表示するページには、正規URLが付きません。ページごとに、別のURLを指定することも、付けないこともできます（`Page::canonical`）。`sitemap.xml`に載るのは、生成したページのうち、正規URLが自分のアドレスと同じものです。"),
                        P("宣言がなければ、どちらも書きません。"),
                    ],
                    more: "[デプロイ](/guide/deploy)",
                },
            },
            Question {
                id: "service-worker",
                en: Text {
                    question: "Can a Hermet site open offline? Why only its generated pages?",
                    answer: &[
                        P("Yes: a site with static generation can declare a Service Worker (`Config::service_worker`). It stores, on the visitor's device, the pages that change only when you deploy, so that they open offline. Hermet writes `/sw.js` itself. A site that declares it cannot place a `sw.js` of its own, because a Service Worker can answer any request with a response it makes, headers included: it could change a page's Content-Security-Policy. A site that does not declare it can place its own; what that Service Worker answers is outside Hermet's checks."),
                        P("A page that the Worker renders on request cannot be stored on the device either way. A page with content per person (a Server Island, `only_for`, `redirect_with`) would leave one person's screen on the device after logout. A page that is the same for everyone but cached for a time (`Cache::Ttl`) would stay as it was while its data changes."),
                        P("So only the pages generated at build time can be stored, and on a site without any, the Service Worker has nothing to do. The one exception is the Service Worker that removes an earlier one."),
                    ],
                    more: "[Static files and static generation](/guide/static)",
                },
                ja: Text {
                    question: "Hermetのサイトは、オフラインで開けますか？ 生成したページだけなのはなぜですか？",
                    answer: &[
                        P("はい。プリレンダリングを使うサイトでは、Service Workerを宣言できます（`Config::service_worker`）。デプロイしたときだけ変わるページを訪問者の端末に保存し、オフラインでも開けるようにします。`/sw.js`はHermetが書きます。Service Workerは、ヘッダーも含めて自分で作ったレスポンスを、どのリクエストにも返せます。ページのContent-Security-Policyも変えられるので、宣言したサイトに独自の`sw.js`は置けません。宣言していないサイトには置けますが、そのService Workerが返す内容は、Hermetのチェックの対象外です。"),
                        P("どちらの場合も、Workerがリクエストを受けて描画するページは、端末に保存できません。人によって変わる内容（Server Island、`only_for`、`redirect_with`）があるページでは、ログアウトしたあとも、その人の画面が端末に残ってしまいます。全員に同じでも、一定時間だけキャッシュするページ（`Cache::Ttl`）では、データが変わっても古いままになります。"),
                        P("そのため、保存できるのはビルド時に生成したページだけです。生成したページがないサイトでは、Service Workerの役割がありません。例外は、以前のService Workerを取り除くためのService Workerだけです。"),
                    ],
                    more: "[静的ファイルとプリレンダリング](/guide/static)",
                },
            },
        ],
    },
    Group {
        en: "Tools and setup",
        ja: "ツールと準備",
        questions: &[
            Question {
                id: "no-account",
                en: Text {
                    question: "Can I try Hermet without a Cloudflare account?",
                    answer: &[
                        P("Yes, on your own machine. Install Rust and the `hermet` command, make a site with `hermet new`, and run it with `hermet dev`. `hermet dev` downloads Cloudflare's Workers runtime (workerd) by itself, so it needs neither Node.js nor Wrangler. A build needs no Cloudflare token."),
                        P("You need an account when you deploy. How Cloudflare's own cache and D1 behave is checked after deploying."),
                    ],
                    more: "[What you need](/guide/setup), [Your first site](/guide/first)",
                },
                ja: Text {
                    question: "Cloudflareのアカウントがなくても試せますか？",
                    answer: &[
                        P("はい、自分のマシンで試せます。Rustと`hermet`コマンドをインストールし、`hermet new`でサイトを作り、`hermet dev`で動かします。`hermet dev`はCloudflareのWorkersランタイム（workerd）を自動でダウンロードするので、Node.jsもWranglerも要りません。ビルドにCloudflareのトークンは不要です。"),
                        P("アカウントが必要になるのは、デプロイするときです。Cloudflare側のキャッシュとD1の動きは、デプロイしてから確かめます。"),
                    ],
                    more: "[準備するもの](/guide/setup)、[最初のサイトを作る](/guide/first)",
                },
            },
            Question {
                id: "node-wrangler",
                en: Text {
                    question: "Do I need Node.js or Wrangler?",
                    answer: &[
                        P("No. The `hermet` command creates a site, checks it, builds it, runs it locally (on workerd) and deploys it (through Cloudflare's API)."),
                        P("Wrangler and Node.js are needed only if you choose `wrangler dev` for the local run in place of `hermet dev`."),
                    ],
                    more: "[What you need](/guide/setup)",
                },
                ja: Text {
                    question: "Node.jsやWranglerは必要ですか？",
                    answer: &[
                        P("いいえ。サイトの作成、チェック、ビルド、ローカルでの実行（workerdを使います）、デプロイ（CloudflareのAPIを使います）は、どれも`hermet`コマンドでできます。"),
                        P("WranglerとNode.jsが必要なのは、ローカルでの実行に、`hermet dev`の代わりに`wrangler dev`を選んだときだけです。"),
                    ],
                    more: "[準備するもの](/guide/setup)",
                },
            },
            Question {
                id: "libraries",
                en: Text {
                    question: "There is no npm. Can I use a JavaScript library, such as a chart or an editor?",
                    answer: &[
                        P("Yes. Put the library's `.js` file in `src/modules/`: each file there is one ES module, and a Client Island loads it with `import(\"uplot\")`. Hermet's Content-Security-Policy allows scripts by hash only, so the build writes the file's hash (`integrity`) into the import map."),
                        P("Write `import(\"name\")`. A static `import … from` is stopped by Safari under that policy, so the build refuses it. For a heavy library, a `load` attribute on the Client Island, such as `load=\"hover\"` or `load=\"visible\"`, keeps the file from loading until it is needed."),
                    ],
                    more: "[Client Islands](/guide/client)",
                },
                ja: Text {
                    question: "npmがなくても、グラフやエディタなどのJavaScriptライブラリを使えますか？",
                    answer: &[
                        P("はい。ライブラリの`.js`ファイルを`src/modules/`に置きます。そこにある各ファイルが1つのESモジュールになり、Client Islandから`import(\"uplot\")`で読み込みます。HermetのContent-Security-Policyは、ハッシュが一致するスクリプトだけを許可します。そのためビルドが、ファイルのハッシュ（`integrity`）をインポートマップに書き込みます。"),
                        P("`import(\"name\")`の形で書いてください。静的な`import … from`は、このポリシーのもとではSafariがブロックするので、ビルドが受け付けません。重いライブラリでは、Client Islandに`load=\"hover\"`や`load=\"visible\"`のような`load`属性を付けると、必要になるまでファイルを読み込みません。"),
                    ],
                    more: "[Client Island](/guide/client)",
                },
            },
            Question {
                id: "build-time",
                en: Text {
                    question: "Is the build slow, with Rust?",
                    answer: &[
                        P("The first run takes a few minutes: installing worker-build, which the build uses, takes 1 to 2 minutes (once), and then the site is built for the first time. Later runs do not repeat this."),
                        P("Hermet keeps what is compiled small: the only external crates it brings into a site's Wasm are workers-rs and the crates workers-rs already uses. Hermet's own CI checks that it adds no other. The crates you add to your site are yours to choose."),
                    ],
                    more: "[What you need](/guide/setup)",
                },
                ja: Text {
                    question: "Rustだと、ビルドは遅いですか？",
                    answer: &[
                        P("最初の1回は数分かかります。ビルドに使うworker-buildのインストールに1〜2分（1回だけ）かかり、そのあとサイトを初めてビルドします。2回目からは、これを繰り返しません。"),
                        P("Hermetは、コンパイルするものを少なく抑えています。サイトのWasmに持ち込む外部クレートは、workers-rsと、workers-rsがすでに使っているクレートだけです。ほかのクレートが増えていないことは、Hermet自身のCIで確かめています。自分のサイトにどのクレートを加えるかは、自由に決められます。"),
                    ],
                    more: "[準備するもの](/guide/setup)",
                },
            },
            Question {
                id: "ai-agents",
                en: Text {
                    question: "Hermet is new. Can an AI coding agent write it well, and is there a guide for agents?",
                    answer: &[
                        P("By itself, it may not. An agent can fall back on the conventions of the frameworks it knows: a page that reads the query string, routes taken from file names, a `wrangler.toml`. None of these is how a Hermet site is written. The build stops some of them and not all: a page's file with no route in the manifest is not an error, and its URL simply answers 404."),
                        P("There is a guide made for agents. Give it to the agent first, so that it writes routes in the manifest and the configuration in `cloudflare.rs`. [`https://hermet.build/llms-full.txt`](/llms-full.txt) is the whole getting-started guide as one Markdown file: have the agent read it before it writes code. [`https://hermet.build/llms.txt`](/llms.txt) is its index, with one line for each chapter and links to the README and the samples."),
                        P("A new site carries notes for agents already: `hermet new` writes `AGENTS.md`, a file an agent reads by itself, with the rules that differ from other frameworks, the commands, and when to read the guide. Nothing has to be handed over by hand there. For a site that exists already, `hermet agents` prints the same notes (`hermet agents > AGENTS.md`), and `hermet update` replaces old notes with the ones of the new version."),
                        P("After that the checks help the agent as they help you. `hermet check` reports problems in the configuration and the templates without building the Worker, with the file and, where it has them, the line and how to fix it. `hermet check --full` also compiles the site, which catches what the Rust compiler and the template macros refuse."),
                    ],
                    more: "[What to read next](/guide/more)",
                },
                ja: Text {
                    question: "Hermetは新しいですが、AIコーディングエージェントはうまく書けますか？ エージェント向けのガイドはありますか？",
                    answer: &[
                        P("何も渡さないと、うまく書けないことがあります。エージェントが、知っているフレームワークの慣習で書いてしまうことがあるからです。たとえば、クエリ文字列を読むページ、ファイル名から決まるルート、`wrangler.toml`です。どれもHermetのサイトの書き方ではありません。ビルドが止めるものもありますが、すべてではありません。マニフェストにルートのないページのファイルはエラーにならず、そのURLが404を返すだけです。"),
                        P("エージェント向けのガイドがあります。先に渡しておくと、ルートをマニフェストに、設定を`cloudflare.rs`に書くようになります。[`https://hermet.build/llms-full.txt`](/llms-full.txt)（英語）は、入門ガイド全体を1つのMarkdownファイルにしたものです。コードを書く前に、エージェントに読ませてください。[`https://hermet.build/llms.txt`](/llms.txt)（英語）はその目次で、各章の1行の説明と、READMEとサンプルへのリンクがあります。"),
                        P("新しく作ったサイトには、エージェント向けの説明が最初から入っています。`hermet new`が、エージェントが自分で読むファイル`AGENTS.md`を書き出します。ほかのフレームワークと違う規則、コマンド、どんなときにガイドを読むかが書かれているので、手で渡すものはありません。すでにあるサイトでは、`hermet agents`で同じ説明を出力できます（`hermet agents > AGENTS.md`）。`hermet update`は、古い説明を新しいバージョンのものに置き換えます。"),
                        P("そのあとは、人が書くときと同じように、チェックがエージェントの助けになります。`hermet check`は、Workerをビルドせずに、設定とテンプレートの問題を報告します。ファイル名に加えて、分かる場合は行と直し方も示します。`hermet check --full`はサイトのコンパイルもするので、Rustコンパイラとテンプレートのマクロが受け付けないものも見つかります。"),
                    ],
                    more: "[次に読むもの](/guide/more)",
                },
            },
            Question {
                id: "workers-rs",
                en: Text {
                    question: "Why does Hermet depend on workers-rs changes that are not merged yet?",
                    answer: &[
                        P("Hermet splits a Worker into two entry points: the default one in front of the cache (the Gate) and a named one behind it (the Shared Renderer)."),
                        P("Writing a named entry point in Rust and calling it through `ctx.exports` needs two workers-rs pull requests that are not merged yet ([#1078](https://github.com/cloudflare/workers-rs/pull/1078), [#1079](https://github.com/cloudflare/workers-rs/pull/1079)). Hermet is pinned to a commit that has both, and the `hermet` command installs the worker-build that fits it. When they are merged and released, Hermet moves to the release."),
                    ],
                    more: "[What will change](/guide/changes)",
                },
                ja: Text {
                    question: "まだマージされていないworkers-rsの変更に依存しているのはなぜですか？",
                    answer: &[
                        P("Hermetは、Workerを2つのエントリーポイントに分けます。キャッシュの手前にあるデフォルトのもの（Gate）と、キャッシュの後ろにある名前付きのもの（Shared Renderer）です。"),
                        P("名前付きのエントリーポイントをRustで書き、`ctx.exports`から呼び出すには、まだマージされていないworkers-rsのプルリクエストが2つ必要です（[#1078](https://github.com/cloudflare/workers-rs/pull/1078)、[#1079](https://github.com/cloudflare/workers-rs/pull/1079)）。Hermetは両方を含むコミットに固定していて、それに合うworker-buildを`hermet`コマンドがインストールします。2つがマージされてリリースされたら、Hermetもそのリリースへ移ります。"),
                    ],
                    more: "[今後変わること](/guide/changes)",
                },
            },
        ],
    },
];
