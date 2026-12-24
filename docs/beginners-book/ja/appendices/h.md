## 付録H　cloudflare.rs設定リファレンス

「表紙を読みたいのに、どのファイルに名前を書いたか思い出せない」。そんなときは、まず表紙のページを作ったプロジェクトで `cloudflare.rs` を開き、`COVERS` を探してください。この付録は、名前が見つかったあと、次に何と見比べたらよいかを引くためのものです。

本書の固定版はHermet `v0.14.0` です。表の中のメソッド名や短い指定は、対応する設定を探すための目印として使ってください。

### ファイルを選ぶ

| 変えたいこと | 最初に開く場所 | 探す目印 |
|---|---|---|
| Workerの名前や接続先 | `cloudflare.rs` | `Worker::new`、`.env` |
| 設定に付けた名前を、書店のプログラムでも使う | `src/lib.rs` | `hermet::bindings!` |
| 定期処理やキューの配達をWorkerで受ける | `src/lib.rs` | `#[event(scheduled)]`、`#[event(queue)]` |
| どのページや関数を呼び出すか | `src/manifest.rs` | `.page`、`.form`、`.cron`、`.consumer` |
| 誰にでも同じものを返すために読んでよい範囲 | `src/manifest.rs` | `.shared_d1`、`.shared_kv`、`.shared_r2` |
| D1にどんな表を用意するか | `db/migrations/DB` など | Bindingの名前の下のSQLファイル |
| ページの画像や音声をどこから読み込むか | `Cargo.toml` | `[package.metadata.hermet]` の `images`、`media` |

同じ `DB` でも、どのデータベースを使うかと、どの表から何行読むかでは、書く場所が違います。読んでよい範囲を決めるマニフェストも、読む行を選ぶSQLも見てください。たとえば `.shared_d1` があるだけで、会員の記録を全員に渡してよいとは言えません。

### 表紙の保存先から設定をたどる

第22章の `gallery` の設定から、説明用コメントを省きました。`local-gallery` と `gallery-covers-local` は手元の例です。Cloudflareから受け取った実際の値ではありません。

```rust
use hermet_config::*;

pub const DB: D1 = D1::binding("DB");
pub const COVERS: R2 = R2::binding("COVERS");

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().build(Build::prerender()).worker(
        Worker::new("gallery")
            .compatibility_date("2026-11-13")
            .env(DB, bindings::d1().id("local-gallery").name("gallery-books"))
            .env(COVERS, bindings::r2().name("gallery-covers-local")),
    ))
}
```

いちばん上の二つの定数と、いちばん下の二つの `.env` を、上下で一組ずつ読んでください。

```text
定数の名前         型        .env の右で選んだもの

DB                 D1        id は local-gallery、name は gallery-books
COVERS             R2        name は gallery-covers-local
```

図H-1　名前の右に書いた型と、つなぐ先の種類をそろえる

`pub const DB: D1 = D1::binding("DB");` の左の `DB` はRustの定数です。丸かっこの中の `"DB"` はWorkerから見える名前です。この例の `hermet dev d1 DB` や、マイグレーションの `db/migrations/DB` で使うのは、引用符の中に書いたほうです。`gallery-books` を代わりに使う場所ではありません。

### 最初の関数から引く

| 探す文字 | 読むところ | 書店での例 |
|---|---|---|
| `site()` | 使えるモードと、その設定を作る関数の対応 | `Site::new(default)` |
| `.mode` | 名前を付けたモードを追加する | `.mode("local", local)` |
| `ctx.require_env` | この設定を作るときに必要な環境変数を読む | `ctx.require_env("LOGIN_DB_ID")?` |
| `Config::new` のあと | そのモードのビルド、Worker、公開用の情報など | `.build`、`.worker`、`.public_origin` |
| `Worker::new` の丸かっこ | Worker名 | `Worker::new("gallery")` |
| `Worker::new(…)` のあと | 互換日、使う機能、何がきっかけで呼ばれるか | `.compatibility_date`、`.env`、`.triggers` |

**`Ctx`** は、設定を作る関数が、選ばれたモードや手元の環境変数を読むために受け取る型です。上の例は `_: &Ctx` として、受け取っても中を見ていません。第40章のようにモードごとに違う設定を読むときは、`ctx` と名付けて使うところがあります。

`Result<Config, ConfigError>` を見つけたら、成功したときがそのモードの設定、失敗したときが理由です。たとえば、読みたい変数がそろわず `?` のところで止まったら、その下にあるWorker名を直しても解決しません。最初に、いま確かめたいモードが合っているかを見ます。

### モードの検査を選ぶ

`hermet check` に付ける `--mode`、`--deploy`、`--full` の違いは、付録Gの「検査とビルドを使い分ける」に表でまとめました。ここでは、`cloudflare.rs` を書く人の側から見て、検査で何がわかり、何がわからないかに絞ります。

| 検査でわかること | 検査ではわからないこと |
|---|---|
| 選んだモードの関数が、エラーを返さずに設定を作れたか | その設定で、実際のアカウントに公開できる権限があるか |
| Bindingの型と、`.env` で結んだ先の種類が合っているか | `.id` や `.name` に書いた名前のデータベースやバケットが、Cloudflareに実在するか |
| `--deploy` を付ければ、公開に必要な設定がそろっているか | 公開したあとに、ブラウザで期待どおりに動くか |

どれもデプロイは行いません。実際に配る場所の名前や、クラウド側の料金の設定も変えません。

`local` という文字自体に、手元だけで動かす力はありません。どの設定を使うかを選ぶのが `--mode`、手元のサーバーを動かすのが `hermet dev` です。`Site::new(default)` しか書いていない `gallery` でも、モードを省いて `hermet dev` で試せます。

モードごとに、設定を作る関数の返したものが使われます。`local` を選んだら、自動的に `default` の設定まで引き継ぐ、という仕組みはありません。二つのモードで同じ書店のコードを動かせるように、たとえばD1やKVに付けた名前と種類をそろえ、実際の接続先を替えます。受け取るキューにも、モードをまたいで同じ受け手の名前を使います。

### Bindingから引く

表の中の `DB` や `JOBS` は、各プロジェクトで決めた名前です。手元のファイルで別の名前を付けたときは、左の名前をそのまま写さず、型と `bindings` の右のつづりを道しるべにしてください。

| 用途 | 名前と型の例 | `.env` で結ぶ先 | 確認する箇所 |
|---|---|---|---|
| D1 | `DB: D1` | `bindings::d1()` | `.id` と `.name` の両方。マイグレーションのフォルダ名も見る（18-5） |
| Workers KV | `NOTICES: Kv` | `bindings::kv()` | `.id` に指定するのは名前空間。中に置くキーは別に指定する（21-2） |
| R2 | `COVERS: R2` | `bindings::r2()` | `.name` はバケット名。キーの先頭を絞る設定は `.shared_r2`（22-5） |
| メールの送信 | `MAIL: Email` | `bindings::send_email()` | `.destination_address` は宛先、`.allowed_sender_addresses` は使える差出人の一覧（17-3） |
| 回数の制限 | `BRAKE: RateLimit` | `bindings::rate_limit()` | `.namespace` と `.simple`。`.simple(2, 60)` は2回、60秒の順（17-7） |
| キューに送る | `JOBS: Queue` | `bindings::queue()` | `.name` に実際のキューの名前（29-2） |
| Durable Objects | `COUNTER: DurableObject` | `bindings::durable_object()` | `.export_name` で指定したクラス名と `.exports` を照合する（30-2） |
| 設定した文字を渡す | `"LOGIN_FROM"` | `bindings::text(from)` | この例は差出人。秘密の値を直接埋め込む場所にしない（25章、40章） |
| 複数の値をまとめて渡す | `"LIMITS"` | **`bindings::json`** | 文字列や数値などを組み合わせたJSONの設定値をWorkerに渡す指定。例は上限の名前と数の組 |
| Workerから公開ファイルを読む | `"ASSETS"` | `bindings::assets()` | Workerがファイルを扱うためのBinding。ファイルがないときに何を返すかは後述の `Worker` の設定 |

同じ「名前」の取り違えでも、見つけられる時点が違います。`COVERS` の型が `R2` のとき、間違ってKVの設定を渡すと、型の組み合わせが合わず、手元で検査が止まります。ところが、別のバケットの名前を渡しても、つづりの違いだけでは、どの店の表紙を使いたいのかHermetにはわかりません。

この版の `hermet deploy` は、D1のデータベース、KVの名前空間、R2のバケット、キューを自動で新しく用意するコマンドではありません。手元の実習で開けたことから、実際の接続先があるとは判断できません。Durable Objectsのクラスは、公開時にその宣言をもとに扱う別の仕組みです。

### 仕事の始まりから引く

| いつ動かすか | `cloudflare.rs` | 書店側でも確かめるところ |
|---|---|---|
| 決めた時刻 | `.triggers` に `triggers::scheduled` | `#[event(scheduled)]` と `.cron`。時刻はUTC。曜日の欄はCloudflareの資料では1が日曜、7が土曜なので、`MON` のような英語の三文字で書くと取り違えない（23-3） |
| キューから配達があったとき | `triggers::queue(RUN)` に `.name` | `#[event(queue)]` と `.consumer`。送り口の `JOBS` と受け手の `RUN` を取り違えない（29章） |
| 配達をやり直し、それでも終えられなかったとき | `.max_retries`、`.dead_letter_queue` | 移した先のキューから受け取る設定と、その確認係の仕事（29-5） |
| 同じカウンターを名前で呼ぶとき | `.exports` の `exports::durable_object`、`.storage("sqlite")` | `#[durable_object]` のクラス名と、`get_by_name` で選ぶひとつの相手を区別する（30章） |
| WebSocketで会話するとき | `.websockets(WebSockets::Enabled)` | `hermet::websocket_classes!` と `.websocket` で登録するエンドポイント（31章） |

`triggers::queue` では、`.retry_delay(秒数)` で再試行までの待ち時間、`.max_concurrency(バッチ数)` でCloudflareが同時に処理するバッチ数の上限を指定できます。手元のシミュレーターでは再試行をすぐに行い、バッチは一つずつ処理します。

同じキューに送って、同じ書店で受け取るなら、`.env` と `.triggers` の両方の `.name` に同じ名前があるか見てください。印刷係が使った `bookshop-prints` はここに二度出てきました。受け取るだけの `bookshop-review` に、送り口のBindingは足しませんでした。

### Durable Objectの名前が変わるとき

`.exports` の一覧に渡す **`Export`** は、一つのDurable ObjectクラスをWorkerでどう扱うかを記す型です。`exports::durable_object` に続けて書く指定が、現在使っているクラスの宣言か、過去の名前の扱いかを読み分けます。この一覧は公開前に確認するためのもので、削除を試す実習は行いません。

| クラスの扱い | 宣言に続く指定 | 併せて見るところ |
|---|---|---|
| 今の名前で使う | `.storage("sqlite")` | Workerが実際に公開するクラス名。Bindingの `.export_name` にも同じ名前を使う |
| 以前の名前から変更する | 以前の名前に `.renamed_to` で変更先を指定 | 新しい名前も同じ一覧に保存方式付きで宣言。コードとBindingは新しい名前に合わせる。公開時にオブジェクトとそのデータを新しい名前へ引き継ぐ |
| クラスの利用を終え、データも削除する | 以前の名前に `.deleted()` | コードからの公開やBindingからの参照が残っていないか。次のデプロイでそのクラスのオブジェクトとデータが削除され、元に戻せない |

一つの名前に対し、このうち一つだけを選びます。たとえば名前を変えるなら、元の名前に変更先を書き、新しい名前に保存方式を書きます。`hermet dev` はCloudflareでのクラス名の変更や削除を実行しません。手元にデータが残っていることは、公開後にも残るという根拠にはなりません。

### ビルド方法を選ぶ

`Config::new()` から始めて `.build` を省略したときの既定は `Build::worker_build().release()` です。第22章の例には、明示的に `Build::prerender()` と書いてありました。どちらでもWorkerは作られますが、ページをいつHTMLにするか、何を追加で指定できるかが違います。

| `.build` へ渡すもの | 使う場面 | 読み方 |
|---|---|---|
| **`Build::worker_build()`** | Workerを作るときの最適化や有効にする機能を個別に指定できるビルド方法 | `.release()` を付けると最適化し、`.features` でCargoの機能を名前で選ぶ。明示的に `Build::worker_build()` だけを渡すと `.release()` は付かない |
| `Build::prerender()` | ビルド時にHTMLにしておくページがある | Workerのビルドに加え、対象ページを生成・検査する。`.release()` や `.features` はこの指定には付けない |

たとえば、営業時間のページを開くときにWorkerを毎回動かしたくないなら、ビルドの設定と `src/manifest.rs` の両方を見ます。`Build::prerender()` でページを生成できるようにし、どのページを生成するかは `.prerender()` などで選びます。`cloudflare.rs` だけでは、営業時間のページを選んだことになりません。

### 公開用ファイルとWorkerの設定

| 探す場所 | 指定 | 何が決まるか |
|---|---|---|
| `Config` | `.service_worker` | 生成したページのうち、どの範囲をオフラインで扱うか。`ServiceWorker::scope("/")` の例は36-5 |
| `Config` | `.service_worker` に **`ServiceWorker::removed()`** | 以前使っていたService Workerの登録と専用キャッシュをブラウザで取り除くための指定 |
| `Config` | `.public_origin` | 公開用URLのもと。`https://hidamari.example` のように末尾のスラッシュを付けない。直接の転送やドメインの取得は行わない |
| `Config` | `.web_analytics` | 計測用のスクリプトを読み込めるようにする。Cloudflareでの計測開始の設定は別（39-8） |
| `Worker` | `.compatibility_date` | Workerがどの時点までの互換性の変更を受け入れるか。公開日、原稿の更新日とは別 |
| `Worker` | **`Worker::compatibility_flags`** | 互換日に加えて個々の互換性の設定を名前で指定するメソッド。設定する名前の一覧を渡す |
| `Worker` | `Worker::observability` | Workers Logsなどの設定をJSONで渡す。ログを残す範囲や量を見直すときの入り口（40-6） |
| `Worker` | **`Worker::assets`** | 静的アセットに対するURLの扱いや見つからないときの動作を設定するメソッド |
| `Worker` | `.domains` | このWorkerに結び付ける独自ドメインの一覧。追加分だけを書かない |

表にない設定もひとつあります。Workers Cachingです。`cloudflare.rs` に何も書かなくても、この版のHermetは、ビルドのときにWorkers Cachingを有効にする設定を書き足します。Worker全体で有効にしたうえで、共通のHTMLを作るShared Rendererのエントリーポイントは有効、リクエストを最初に受けるGateのエントリーポイントは無効です（4-2、付録K）。サイトの側で書き換える場所ではないので、ここを探しても見つかりません。料金の数え方への影響は、4-2のコラムで公式の資料から確かめられた範囲を読んでください。

#### ブラウザに前の案内が残る

以前、`ServiceWorker::scope("/")` を指定していたサイトが、オフラインの機能を終えるとします。設定からその一行を消しただけでは、すでに訪れた人のブラウザに旧版の登録が残ります。`ServiceWorker::removed()` を指定すると、Hermetは `/sw.js` に、以前の登録とHermetが作ったキャッシュを片づけるためのプログラムを用意します。手元で設定を直した時点で、全員のブラウザから一斉に消えるわけではありません。

#### URLの末尾や、見つからないページの扱いを変える

`Worker::assets` には、`Assets::new()` から始めた設定を渡せます。`.html_handling` は、HTMLを配るときにURLの末尾のスラッシュなどをどう扱うか、`.not_found_handling` は、対応するファイルが見つからないときの扱いです。固定版が受け付ける値を、入力を見直すときのために並べます。

| 指定 | 使える文字列 |
|---|---|
| `.html_handling` | `auto-trailing-slash`、`force-trailing-slash`、`drop-trailing-slash`、`none` |
| `.not_found_handling` | `none`、`404-page`、`single-page-application` |

ここで決まるのは公開ファイルの扱いです。たとえば本の番号を受け取ったRustの関数で、該当する本が表になくて `404` が返ってきたなら、まず調べる場所はその関数です。どちらも「見つからない」と出るからといって、静的アセットの設定を変えると同じように直るわけではありません。

### アカウントとURLの決まり

- **`Config::account_id`** は、公開先のアカウントIDを設定に書く指定です。この版のHermetでは、指定があれば環境変数 `CLOUDFLARE_ACCOUNT_ID` より優先されます。APIトークンとは役割が違います。
- `Worker::workers_dev` は、`workers.dev` のアドレスでこのWorkerを開けるようにするかを指定します。これを省いた場合、`.domains` に一つでも名前があれば無効、一つもなければ有効です（Wranglerと同じ決まり）。
- `Worker::preview_urls` は、Workerの特定の版を直接開くための**バージョンURL**を使えるようにするかを指定します。`preview URLs` は、バージョンURLの以前の呼び名です。省いた場合は、上で決まった `workers_dev` と同じ値になります。

自分のドメインを付けていないひだまり書店のように、どちらも省いたサイトでは、`workers.dev` もバージョンURLも有効で送られます。Cloudflareの資料によれば、バージョンURLは有効なら誰でも開けます（4-6）。古い版に載せてはいけないものが残っていると、直した版を送ったあとでも、その版のURLから読めるかもしれません。

この版のHermetでは、`.workers_dev(false)` と書けば、`.preview_urls` を省いたときのバージョンURLも同じく無効として送ります。ソースコードに書かれた決まりで、Cloudflareに送って確かめたものではありません。また、Cloudflareの資料には、ダッシュボードで `workers.dev` を止めるだけではバージョンURLは止まらない、とあります。止めたい意図をはっきりさせるなら、`.preview_urls(false)` も一緒に書いておくと、読む人も取り違えません。

`.domains` に空でない一覧を渡すと、公開時にその一覧が基準になります。すでに結び付いていた名前を一覧から外すと、その名前が外れることがあります。一方、指定そのものを省いた場合と、空の一覧を渡した場合、この版のHermetは結び付いている名前を変更しません。手元の検査を通っても、実在する名前の管理者や、現在の割り当てまでは確かめられません。

### 検査に出た文字から引く

| 表示の一部 | 最初に見るところ |
|---|---|
| `config.missing` | サイトのフォルダにいるか。`pwd` と `ls` で `cloudflare.rs` の場所を確かめる |
| `config.wrangler_file` | 同じ場所に `wrangler.toml`、`wrangler.json`、`wrangler.jsonc` がないか。この版のHermetで読むサイト設定は `cloudflare.rs`。他の道具の設定は中身を確かめずに消さない |
| `config.mode_unknown` | `Site::new` と `.mode` の一覧に、選んだ名前があるか |
| `config.unevaluated` | その表示より上にある最初の原因。Rustの型の違い、依存先の場所、必要な環境変数などを順に見る |
| `config.checks_skipped` | 設定が読めず、一部の検査を飛ばしている。原因を直してから、同じ条件でもう一度検査する |

### 確認した範囲

固定版の `crates/hermet-config/src/lib.rs` と `README.md`、手元の実習サイトで設定を照合しました。設定のライブラリに付属する37件のテストも通りました。実際の公開、ドメインやクラスの変更、メールの送信はしていません。

Cloudflare側の説明は、2026年12月13日に公式資料の[Bindings](https://developers.cloudflare.com/workers/runtime-apis/bindings/)と[Compatibility dates](https://developers.cloudflare.com/workers/configuration/compatibility-dates/)で確認しました。
