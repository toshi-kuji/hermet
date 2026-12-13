## 付録F　SQL入門とSQLite

「鈴木さんが星を付けた本はどれですか。それぞれ何人が選びましたか」。この問いに答えるとき、本の番号と書名は目録にあり、鈴木さんがどの本に星を付けたかは、また別の表にあります。二つの表に同じ一冊の番号があれば、そこを手がかりに書名まで取り出せます。

この付録は、知りたいことから開いてください。途中のSQLを順番に読んでいくと、三冊の目録と二人の星の記録から、自分の棚を調べるところまでたどれます。

### 何をしたいときに、何を探す？

| 知りたいこと | SQLの目印 | 本文で使ったところ |
| --- | --- | --- |
| どんな表を作るか | `CREATE TABLE`、`PRIMARY KEY` | 18-3、18-5 |
| ひとつの行に何を書くか | `INSERT INTO`、`VALUES` | 18-5、19-2 |
| 欲しい行を選ぶ | `SELECT`、`FROM`、`WHERE` | 18-4 |
| 行の順を決める | `ORDER BY`、`ASC`、`DESC` | 18-4、35-4 |
| 一部だけ取り出す | `LIMIT`、`OFFSET` | 23-6、35-4 |
| すでにある行を直す、消す | `UPDATE`、`SET`、`DELETE` | 19-3〜19-5 |
| 値を後で渡す | `?1`、`?2` | 19-6 |
| 二人の記録を混ぜない | `WHERE`、`AND`、複合主キー | 27-2〜27-4 |
| 言葉から探す | `LIKE`、`OR` | 35-3 |
| 同じ番号で二度追加しない | `ON CONFLICT`、`DO NOTHING` | 23-4、27-3、29-4 |
| 変更をまとめて確定する | D1の `batch` | 35-8 |
| 二つの表をつなぐ | `JOIN`、`ON` | この付録の図F-2 |
| 星が0件の本も数える | `LEFT JOIN`、`GROUP BY`、`COUNT` | この付録の「一冊ずつ、星の数を調べる」 |
| 星が付いていない本を探す | `LEFT JOIN`、`IS NULL` | この付録の「見つからないものだけを選ぶ」 |
| 探すときに読む行が多い | `CREATE INDEX` | この付録の末尾。`rows_read` は40-7 |

SQLは、表から読みたいものや、加えたい変更を書くための言葉です。その指示を実行するソフトウェアのひとつがSQLiteです。CloudflareのD1でも、SQLiteのSQLを使って表を扱えます。手元のSQLiteに使える機能のすべてを、D1やHermetのどの関数からでも使えるわけではありません。

### 例にする二つの表

本書では、目録の表を第18章の `catalog` で、星を付けた記録の表を第27章の `signin` で作りました。同じひだまり書店の仕事でも、サイト（プロジェクト）は別々です。ここでは紙の上に二つの表を並べて考えるために、同じ場所に両方を置いた練習用の例を作ります。既存のプロジェクトのD1には書き込みません。

目録の三冊目は、第18章で読み聞かせの会のために加えた『絵本の読み聞かせ』です。一番安い本を探したり、星が一つも付いていない本を探したりするときに、この一冊が役に立ちます。

```text
books 目録                                        favorites 星を付けた記録

id  title              author      price_yen      member_id    book_id
1   はじめてのRust      山田太郎         2800      member-1         1
2   Cloudflare入門      鈴木花子         3200      member-2         1
3   絵本の読み聞かせ    森あかり         1600      member-2         2
```

図F-1　同じ番号が指す一冊を、左と右の表で探す

左の目録の `id` は、本の番号です。右の `book_id` も、本の番号です。一番の本は目録に一行だけあって、星の表には二度出てきます。二人の人が、別々に同じ本を選んだからです。

右の `member-1` を田中さん、`member-2` を鈴木さんとします。番号は説明用で、本人の確認が必要なときには、セッションで確かめた値を使います。この表の鈴木さんと、目録にある著者の鈴木花子さんとの間に、関係があるかどうかはわかりません。名字で結び付ける理由はありませんね。

#### 練習用のSQLiteで、同じ二つの表を用意するには

以下は、ほかの表がひとつもない、空のSQLiteで順に試せるSQLです。紙の上で読むだけでも、図F-1から始められます。

手元で動かすなら、SQLite本体に付いてくる `sqlite3` というコマンドを使います。macOSには最初から入っていることが多く、Linuxではパッケージとして入れられます。Windowsでは、SQLiteの公式サイトから入手します。ターミナルで、ファイル名を付けずに次の一語だけを打ちます。

```sh
sqlite3
```

ファイル名を渡さないと、`sqlite3` はメモリの上に空のデータベースを用意します。手元の版（3.45.1）では、最初に `Connected to a transient in-memory database.` と表示され、`sqlite>` の後ろにSQLを打てるようになりました。この付録のSQLを上から順に貼り付けると、結果は `絵本の読み聞かせ|1600` のように、列と列の間を `|` で区切った形で出ます。終えるときは `.quit` と打ちます。そこで、作った表も中身もすべて消えます。

本書で使ってきた `hermet dev d1` は、ここでは使いません。あのコマンドは、起動中の書店のD1にSQLを届けるためのものです。練習の表を作ったり、行を消したりすると、その書店の手元の記録に手を加えることになります。

`CREATE TABLE` に **`TEMP`** を挟むと、SQLiteで、開いているその接続が終わるまでの一時的な表を作れます。途中で接続を閉じると、表も中身も残りません。`sqlite3` で `.quit` と打つのが、その接続を閉じる操作です。

```sql
CREATE TEMP TABLE books (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    author TEXT NOT NULL,
    price_yen INTEGER NOT NULL
);

CREATE TEMP TABLE favorites (
    member_id TEXT NOT NULL,
    book_id INTEGER NOT NULL,
    PRIMARY KEY (member_id, book_id)
);

INSERT INTO books (id, title, author, price_yen) VALUES
    (1, 'はじめてのRust', '山田太郎', 2800),
    (2, 'Cloudflare入門', '鈴木花子', 3200),
    (3, '絵本の読み聞かせ', '森あかり', 1600);

INSERT INTO favorites (member_id, book_id) VALUES
    ('member-1', 1),
    ('member-2', 1),
    ('member-2', 2);
```

`VALUES` のあとの丸かっこひと組が一行分です。文字列は半角の一重引用符で囲み、価格は `2800` のように桁区切りなしで書きます。行と行の間はコンマ、文の終わりは `;` です。

### 一つの表を読む

いま一番安い本を一冊だけ選びたいとします。読みたいのは書名と価格です。次の問い合わせを、どの表のどの範囲に答えてもらうのか、順に見てください。

```sql
SELECT title, price_yen
FROM books
ORDER BY price_yen ASC, id ASC
LIMIT 1;
```

| 場所 | ここで決めたこと |
| --- | --- |
| `FROM books` | 目録を読む |
| `ORDER BY price_yen ASC` | 値段の小さいほうを先にする |
| `, id ASC` | 値段が同じなら番号の小さいほうから |
| `LIMIT 1` | 先頭の一件だけにする |
| `SELECT title, price_yen` | 受け取るのは書名と価格 |

返ってくるのは『絵本の読み聞かせ』、1600円です。`ORDER BY` を書かずに「一件だけ」と頼むと、安いものから選んでもらえるという約束はありません。何をもって一番とするかを先に決めます。

次に、一番の本に星を付けた人を調べます。

```sql
SELECT member_id
FROM favorites
WHERE book_id = 1
ORDER BY member_id;
```

結果は `member-1` と `member-2` の二行です。左端の列が二つの表で違うことに注意してください。`books` で `id = 1` なら本を一冊選び、`favorites` で `book_id = 1` ならその一冊を選んだ人の記録を取り出します。

### 二つの表をつないで書名まで読む

右の表で、鈴木さんの行をたどってみましょう。`book_id` は1と2です。その番号を持って目録へ移ると、『はじめてのRust』と『Cloudflare入門』にたどり着きます。同じ仕事をひとつのSQLで頼めます。

```sql
SELECT books.id, books.title
FROM favorites
JOIN books ON books.id = favorites.book_id
WHERE favorites.member_id = 'member-2'
ORDER BY books.id;
```

**`JOIN`** は、複数の表の行を組み合わせて読む指定です。続く **`ON`** は、どの行同士を組にするか、その条件を書き始める合図です。`books.id` は、`books` の `id` という意味です。左右どちらの表の列なのか、点の左の名前でわかります。

```text
左の表の一行      つなぐ条件          右の表の一行

member-2   1      ── 1 と 1 ──→     1  はじめてのRust
member-2   2      ── 2 と 2 ──→     2  Cloudflare入門
```

図F-2　このSQLでは星の表から始め、目録に書名を尋ねる

`ON` に書いたのは、本の番号が同じという条件です。`WHERE` に書いたのは、鈴木さんが星を付けたという条件です。前者だけなら、田中さんが一番に付けた星の記録も組に入ります。会員専用のページでは、本人の分に絞る条件を忘れないようにしましょう。

ここでの `'member-2'` は紙の上で答えを確かめるための固定値です。書店では、この位置を `?1` にし、あとから値を渡します。`'?1'` と引用符で囲むと、疑問符と数字でできた文字列になってしまいます。

### 一冊ずつ、星の数を調べる

書店の人が「まだ一つも星がない本も知りたい」と言いました。今度は目録のほうを先に置き、星のついた記録が一行も見つからない本も結果に残します。

```sql
SELECT books.id, books.title, COUNT(favorites.member_id) AS stars
FROM books
LEFT JOIN favorites ON favorites.book_id = books.id
GROUP BY books.id, books.title
ORDER BY books.id;
```

**`LEFT JOIN`** は、条件に合う相手が見つからないときにも、左に書いた表の行を残すつなぎ方です。相手がいなかった場所には `NULL` が入ります。**`GROUP BY`** で、指定した列の値が同じ行をひと組にまとめます。この場合は、一冊ずつの組ができます。

**`COUNT(列名)`** は、その列に `NULL` 以外の値が入っている行を数える書き方です。`AS stars` で、その数に `stars` と名前を付けました。

| id | title | stars |
| --- | --- | --- |
| 1 | はじめてのRust | 2 |
| 2 | Cloudflare入門 | 1 |
| 3 | 絵本の読み聞かせ | 0 |

三番の本にも一行あります。けれども、その行には、星を付けた人の番号が入っていません。ここで `COUNT(*)` とすると、残した行自体を数えるので、三番にも1と出ます。星が付いていなければ0と出したいから、相手側にある会員の列を数えました。

#### 数え始める直前を読みたい

どの本にも1以上の星が付いてしまったら、`COUNT` から目を離して、いったん組を作るところまでを書きます。上のSQLから `GROUP BY` を外し、数える前の `favorites.member_id` をそのまま出してみましょう。

```sql
SELECT books.id, favorites.member_id
FROM books
LEFT JOIN favorites ON favorites.book_id = books.id
ORDER BY books.id, favorites.member_id;
```

| `books.id` | `favorites.member_id` | `COUNT(*)` で数えるか | `COUNT(favorites.member_id)` で数えるか |
| --- | --- | --- | --- |
| 1 | `member-1` | 数える | 数える |
| 1 | `member-2` | 数える | 数える |
| 2 | `member-2` | 数える | 数える |
| 3 | `NULL` | 数える | 数えない |

一番の本には二人いるので、目録に三冊しかなくても、途中の行は四つになります。結果に同じ本の番号が二度出たときは、先に右の列を確かめます。ここで番号の重複を消してしまったら、二人分の星をひとつと数えることになってしまいます。

逆に三番がまるごと消えた場合は、`LEFT JOIN` の左に置いた表と、後ろの `WHERE` を見直します。右の列が `NULL` の行をいったん残しても、そのあとで会員番号が `member-2` と等しい行だけに絞れば、三番は結果に残れません。

### 見つからないものだけを選ぶ

三番だけを抜き出す方法もあります。**`IS NULL`** は、その列に値がないかを調べる指定です。

```sql
SELECT books.id, books.title
FROM books
LEFT JOIN favorites ON favorites.book_id = books.id
WHERE favorites.member_id IS NULL
ORDER BY books.id;
```

`favorites` には `member_id TEXT NOT NULL` と書きました。対応する星がある行なら、必ず会員の列に値があります。だから、この問い合わせでは、その列が `NULL` という印を使って、相手の行がなかったと判断できます。結果は三番の『絵本の読み聞かせ』一件です。

| 困ったとき | 読み分けるところ |
| --- | --- |
| `NULL` を探す | `= NULL` で比べず、`IS NULL` と書く |
| 空の文字列を探す | `= ''` は、長さが0の文字列と等しいかを調べる |
| 一件もなかった | `SELECT title` なら返ってくる行が0件 |
| 件数を調べた | `GROUP BY` を付けずに `SELECT COUNT(*)` で数えれば、全体で0件のときも数の0を持つ一行が届く |

### 書き替える前に、同じ条件で読む

練習用の二つの表だけで、田中さんの星を一度外して、もう一度戻します。最初の問い合わせの条件と、次の削除の条件を見比べてください。

```sql
SELECT member_id, book_id FROM favorites
WHERE member_id = 'member-1' AND book_id = 1;

DELETE FROM favorites
WHERE member_id = 'member-1' AND book_id = 1;

SELECT member_id FROM favorites
WHERE book_id = 1 ORDER BY member_id;

INSERT INTO favorites (member_id, book_id)
VALUES ('member-1', 1);
```

途中の `SELECT` で一番の本に残っていたのは、鈴木さんの `member-2` の一行です。本の番号だけで消していたら、こちらも消えていました。最後に戻したあとは、図F-1と同じ三件です。

本の値段を直すなら、選ぶのは目録のほうです。ここでも、練習用の表で、対象を読み、書き替えた結果を確かめ、元の値に戻します。

```sql
SELECT id, price_yen FROM books WHERE id = 3;

UPDATE books SET price_yen = 1700
WHERE id = 3 RETURNING id, price_yen;

UPDATE books SET price_yen = 1600
WHERE id = 3 RETURNING id, price_yen;
```

三番の価格が1600、1700、1600と読めます。`WHERE` のない `UPDATE` や `DELETE` では、表の全行が変更の対象になります。手を動かす前に、表の名前、条件、実際に変えたい行数を確認してください。

一方、先に `SELECT` で見たというだけでは、そのあと別の人が書き込むことを防げません。変更するときにも必要な条件を指定し、`RETURNING` などで結果を読み取ります。複数の文を一緒に確定したいときは、35-8で扱った一括変更の出番です。

### 同じ星をもう一度受け取ったら

田中さんが一番に星を付けた記録は、すでに表に戻っています。二つの画面から続けて同じ一冊に星を付けたとき、先に入った行をそのまま残したい。ここでは、`favorites` の主キーに合わせて、重なったときの処理を指定します。

```sql
INSERT INTO favorites (member_id, book_id)
VALUES ('member-1', 1)
ON CONFLICT(member_id, book_id) DO NOTHING;

SELECT member_id, book_id FROM favorites
WHERE book_id = 1 ORDER BY member_id;
```

結果は `member-1` と `member-2` が一行ずつで、どちらの `book_id` も1です。星を付けることは、ここでは「この組をひとつ残す」と決めました。毎回一冊ずつ注文を追加する仕事なら、同じ人が同じ本を二度選んでも、別々の注文かもしれません。何を同じ一件と数えるかで、使う列が変わります。

| 同じ一件とみなすもの | 重なりを確かめる対象 | あとから同じものが来たとき |
| --- | --- | --- |
| この付録の星 | 会員と本の組 | 星がひとつ残る。ほかの会員も同じ本に星を付けられる |
| 23-4の入荷予定 | 報告の番号 | 最初の冊数と記録した時刻が残る。訂正には新しい番号が要る |
| 第29章の印刷依頼 | 依頼の番号 | 同じ依頼が届き直しても、完了の記録を重ねて増やさない |

`ON CONFLICT` のあとに書いた列には、同じ組を二度入れない決まりが必要です。練習用の表では、冒頭の `PRIMARY KEY (member_id, book_id)` がその役です。途中の `JOIN` で使った `ON` はどの行同士をつなぐかを指定するもので、ここの `ON CONFLICT` とは別の仕事です。

### 結果は一行なのに、多くの行を読んでいる

最も安い本を一冊だけ表示するSQLに戻ります。`LIMIT 1` を付けると、返す行は多くて一行。では、表の中から先頭の一冊を選ぶまでに、何行を調べるでしょう。価格順に並んだ手がかりがなければ、最後の行にもっと安い本があるかもしれません。

**`CREATE INDEX`** は、指定した列の値から行を探しやすくする索引を作るSQLです。この例では、価格と本の番号の順にたどれるようにします。練習用の表で一度だけ実行します。

```sql
CREATE INDEX books_by_price ON books (price_yen, id);

SELECT title, price_yen
FROM books
ORDER BY price_yen ASC, id ASC
LIMIT 1;
```

`books_by_price` は索引に付けた名前です。`ON books` で対象の表、丸かっこの中で左から先に使いたい列を決めます。結果は索引を作る前と同じ『絵本の読み聞かせ』、1600円です。`ORDER BY` を外すと、索引を作ってあっても、その順で返してくれるとは限りません。

| よくある調べ方 | 索引を考える前に見ること |
| --- | --- |
| 本の番号から一冊を引く | `id` はすでに主キー。まず、同じ列のために何を追加したいのかを確かめる |
| 価格順で最初の何冊かを読む | `ORDER BY` の先頭が価格で、同額のときの順も決まっているか |
| 会員ごとに星を付けた本を読む | `favorites` の主キーは会員の番号から始まっている |
| 一冊ごとに星を付けた会員を読む | `WHERE book_id = 1` では、本の番号から探したい。上の主キーの先頭とは違う |

索引を使うかどうかはSQLiteが決めます。三冊だけの目録で、結果が一行返ったことから、読む行数や処理時間が減ったとは言えません。D1なら、同じ問い合わせ、同じデータで、40-7の `rows_read` を比べるのが出発点です。

索引には保存場所が要りますし、本を追加したり値段を変えたりすれば、索引も更新する必要があります。よく使う `WHERE` や `ORDER BY` を先に選び、読み取りと書き込みの両方を見て、足す効果があるかを考えます。ここで確かめたのは手元のSQLiteでの結果までです。
