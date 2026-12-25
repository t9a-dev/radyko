# 付録 B-3: 状態とデータの流れを分ける — `RadikoAuth` の refresh を actor 化してみた結果と、パイプライン段を actor にしない判断

この付録は本編 `docs/README.md` Step 9「アダプタ内の共有状態を測る（`RadikoAuth` の refresh を actor 化してみる）」の
詳説版です。[付録 B-2](design-notes-actor.md)（= Step 8 の詳説）の続編として読みます。

B-2 では `RecorderState` を actor 化し、`AppState::config` は `RwLock` のまま残す併存を作りました。
Step 9 ではその判断軸（「書き込み経路を数える」）を機能モジュールの内部へ向け直します。
対象は `radiko/` の中にある `RadikoAuth` です。そして同時に同じ発想を当てはめてはいけない場所
（タイムフリーダウンロードのパイプライン段）を切り分けます。ここを誤ると「actor を増やすこと」が目的になります。

> Step 8 と同じ形（`mpsc` + `oneshot` + 1 タスク所有）を `RadikoAuth` へ
> 移すと、単一フライトのテストで失敗します（§4.1）。競合の実在（§3）は確かでしたが、
> 道具は同じになりませんでした。`RadikoAuth` は「まるごと置き換わる不変値」なので、
> コマンド channel ではなく値の配信（`watch`）と世代番号による単一フライトが合います（§4.2）。
> 判断軸は同じでよい。形は状態から選ぶ。これが Step 9 の中身です。

> 本編 Step 9 は Step 3-B 完了後の構造（`radiko/api/auth.rs`・`radiko/client.rs`・
> `radiko/api/stream.rs`）を前提にします。この付録のコード例も同じ現行構造の引用です。

---

## 1. 判断の物差しを 1 本増やす

B-2 §1 の表は「同じ状態を、ロックで守るか、1 タスクに所有させるか」の対比でした。
どちらを選ぶにせよ、前提が同じです。共有可変状態が存在すること。

パイプラインの各段はこの前提を満たしません。段が扱うのは流れているデータで、
ある瞬間には必ず 1 つのタスクが所有し、次へ move すると自分では持たなくなります。
所有すべき状態がないので、直列化すべきものもありません。

| 問い | 状態（`RecorderState` / `RadikoAuth`） | データの流れ（timefree の各段） |
|---|---|---|
| 複数のタスクが同じ値を見るか | する（`Arc` で共有） | しない（所有権が move する） |
| 書き込み経路は 1 本に束ねられるか | 束ねるべき（複数ある） | 束ねるものがない |
| 直列化しないと壊れるか | 取りこぼす（`read → modify → write`） | 壊れない（段ごとに独立） |
| 正しい道具 | 状態の形から選ぶ（下表） | `Stream` + `buffer_unordered` |

状態の場合でも、道具は状態の形で決まります。ここが Step 8 と Step 9 の分岐点です。

| 状態の形 | 合う道具 | radyko での実例 |
|---|---|---|
| 逐次的に変わるコレクション（追加・削除・走査） | actor（`mpsc` コマンド + `oneshot` 応答） | `RecorderState`（Step 8） |
| まるごと置き換わる不変値 | `watch`（値の配信）+ 直列化された生成（単一フライト） | `RadikoAuth`（Step 9） |
| 読み手が多数・書き込みはほぼ無い | `RwLock` のまま | `AppState::config`（Step 8 で変更しない） |

状態を持たない段を actor にすると「状態を持たない actor」= タスク + channel になります。
`Stream` が面倒を見てくれているものを、すべて手で書き直すことになります（§2.3 の表）。

---

## 2. timefree パイプラインの段を棚卸しする（実測）

### 2.1 段の分解

`recording/timefree.rs` の `exec` を追うと、処理は 7 つの段に分かれています。

| # | 段 | 実装箇所 | 段が所有する共有可変状態 |
|---|---|---|---|
| 1 | 放送済み予約 ID の収集 | `timefree.rs` の `exec` → `recorder_state.collect_aired_program_ids` | なし（既に actor の `RecorderState` が所有。ここはクエリ側） |
| 2 | 番組情報への解決 | `timefree.rs` の `resolve_programs` → `discovery::resolver::resolve_program_ids` | なし |
| 3 | プログラム単位の並列実行 | `timefree.rs` の `concurrent_timefree_downloads`（`stream::iter(...).buffer_unordered(2)`） | なし |
| 4 | 認証のリフレッシュ | `concurrent_timefree_downloads` 内の `refresh_auth()` → `radiko_client.refresh_auth()` | ある ← `RadikoAuth`（§3） |
| 5 | medialist URL の逐次取得 | `radiko/api/stream.rs` の `stream_timefree_medialist_urls`（`buffer_unordered(2)`） | 所有はなし。ただし §3 の `RadikoAuth` を読む（guard を取り直す） |
| 6 | セグメント取得と結合 | `recording/hls.rs` の `download_timefree_program` / `collect_audio_segments` + `media/audio_segments.rs` | なし（`AudioSegments` は 1 プログラム専有） |
| 7 | 検証と予約削除 | `timefree.rs` の `handle_download_result` → `recorder_state.delete_reserved_program` | なし（actor へコマンド送信） |

書き込み競合があるのは 4 段目だけです。1 と 7 は既に actor（`RecorderState`）へ正しく接続されています。
2・3・6 は所有する状態がありません。5 は所有しませんが §3 の `RadikoAuth` を読みます
（読むだけなので actor の対象ではなく、§3.3 の guard 保持の問題として現れます）。

### 2.2 独立した段の非同期処理は `Stream` で実現済み

radyko は既にパイプライン構成です。道具が `Stream` でも、段に分けて並列に進めるという発想は
既に取り入れられています。

```rust
// src/recording/timefree.rs（concurrent_timefree_downloads。現行。抜粋）
futures::stream::iter(programs)
    .map(move |program| { /* 1 番組ぶんのダウンロード */ })
    .buffer_unordered(download_concurrency)   // ← 同時実行数がバックプレッシャになっている
    .boxed()
```

同じ形が `radiko/api/stream.rs` の `stream_timefree_medialist_urls`（seek 時刻 → medialist URL）と
`discovery/resolver.rs` の `resolve_program_ids` / `resolve_selectors`（番組 ID → 番組情報）にもあります。
同時実行数は `RADYKO_CONCURRENCY`（`lib.rs` の定数、値は 2）で統一されています。

> Rust における非同期パイプラインの抽象は `Stream` です。`buffer_unordered(N)` は
> 「N 個だけ先に進める」というバックプレッシャを内蔵しています。段を task + channel に置き換えると、
> この N を `mpsc::channel(N)` のサイズとして手で決めることになります。

### 2.3 段を actor にすると、手で書き直すことになるもの

| `Stream` が面倒を見るもの | 手書き actor で起きること |
|---|---|
| バックプレッシャ（`buffer_unordered(N)`） | `mpsc::channel(N)` の境界を自分で設計・調整する |
| 完了の合図（イテレータの終端で自動） | 「誰が channel を閉じるか」の drop 規律 |
| エラー伝播（`Result` がそのまま流れる） | 値とエラーで型が違うため、エラーもメッセージとして運ぶ |
| 段の単体検証 | 純粋な変換関数としてテストできない（task・時刻・channel が必要） |

表の 3 行目（エラー伝播）は、このコードベースで既に起きていることです。

```rust
// src/recording/hls.rs（start_read 内の spawn。現行）
tokio::spawn(
    async move {
        // エラーをチャネル経由で伝搬する          ← 著者自身のコメント
        // handle_hls_stream自体は無限ループなので正常系で値を返さないのでエラーのみ処理
        if let Err(e) = this.handle_hls_stream(&media_playlist_url.clone(), tx.clone()).await {
            error!("handle hls stream error: {:#?}", e);
            let _ = tx.send(Err(e)).await;
        }
    }
    .in_current_span(),
);
```

`start_read`（`recording/hls.rs`）は無限ストリームなので `Stream` で書けず、`mpsc` を使っています。
その結果「エラーも channel で運ぶ」という追加の決まり事が生まれました。
有限の段を actor にすると、このコストを各段に再現することになります。

> `hls.rs` の `start_read` は「無限に続くもの」だから channel が正しいのであって、
> 「パイプラインだから channel が正しい」のではありません。ここを混同しないこと。

---

## 3. 同じ経路に残っている競合（`RadikoAuth`）の実測

### 3.1 書き込み経路を数える

```rust
// src/radiko/client.rs（impl RadikoClient の refresh_auth。現行）
async fn refresh_auth(&self) -> anyhow::Result<()> {
    let refreshed_auth = self.auth_state.read().await.refresh_auth().await?;  // read + ネットワーク
    {
        let mut auth_state_guard = self.auth_state.write().await;             // write（無条件上書き）
        *auth_state_guard = refreshed_auth;
    }
    Ok(())
}
```

`read → modify → write` を `await` をまたいで実行しています。B-2 §3 の `delete_reserved_program`
（「削除 → 永続化」）とまったく同じ形です。書き込み経路は 2 本以上あります。

| 呼び出し元 | 場所 | 同時実行数 |
|---|---|---|
| タイムフリー ダウンロード | `recording/timefree.rs` の `concurrent_timefree_downloads` 内 | `buffer_unordered(2)` の内側なので 2 本同時に |
| ライブ録音（spawn されたタスク） | `recording/live.rs` の `spawn_reserve` 内 | 予約した番組数ぶん |

`RecorderState` を actor 化したのと同じ理屈が、そのまま成立します。

### 3.2 実測した 4 つの事実

| 事実 | 出典 | 設計への含意 |
|---|---|---|
| `RadikoAuth::refresh_auth` は `&self` を使わない（`credential` だけ読む） | `radiko/api/auth.rs` → `Self::init(self.inner.credential.clone())` | どの refresh 結果も等価。同時リクエストを 1 回に束ねるのは常に安全 |
| `init()` は 4 往復（資格情報ありで 6 往復） | `get_public_auth_key`（playerCommon.js）, `init` 内の area_id 取得, `Self::login`（login + login_check）, `init` 内の auth1 / auth2 | 重複認証の実コスト。呼び出しごとに 4〜6 往復が radiko に飛ぶ |
| `RadikoAuth` は `Clone` + `inner: Arc<RadikoAuthRef>`（不変） | `RadikoAuth` / `RadikoAuthRef`（`radiko/api/auth.rs`） | スナップショットの共有は Arc clone 1 回。値の配信コストは無視できる |
| 1 回の URL 組み立てで read guard を 3 回取り、1 個目は network await をまたいで保持し続ける | `get_medialist_url_for_timefree`（http_client）→ `timefree_stream_url`（lsid / area_free） | `RwLock` では直せない欠陥が 3 つ（§3.3） |

### 3.3 同じ guard が生む 3 つの欠陥

`RwLock` は「1 回の guard 内」では一貫性を保証します。しかし `stream.rs` は
guard を取り直し、しかも 1 個目を network await をまたいで保持し続けます。

```rust
// src/radiko/api/stream.rs（get_medialist_url_for_timefree。現行。抜粋）
pub async fn get_medialist_url_for_timefree(&self, program_id: ProgramId, seek_start_at: SeekStartAt)
    -> anyhow::Result<String> {
    let master_playlist_res = self
        .inner
        .radiko_auth
        .read()                                   // ← guard1（A 世代の http_client）
        .await
        .http_client()
        .get(self.timefree_stream_url(program_id, seek_start_at).await)  // ← 中で read を 2 回（B/C 世代の lsid・area_free）
        .send()
        .await?;                                  // ← guard1 はこの文の終わりまで生きている
```

Rust の一時値の破棄は文の終わり（`;`）までです。つまり guard1 は
`timefree_stream_url` の中と `.send().await`（HTTP 1 往復）をまたいで保持されます。
そこから 3 つの欠陥が出ます。

| 欠陥 | 何が起きるか | 確度 |
|---|---|---|
| 取りこぼし（§3.1） | 最後の write が、他のより新しいトークンを上書きする | 論理的に確定 |
| 書き込みのブロック | guard1 が HTTP 1 往復ぶん生きるため、`refresh_auth` の `write()`（`client.rs`）がその間待たされる。tokio の `RwLock` は write-preferring + FIFO（「先に並んだ write を終えるまで read は渡さない」）なので、後から来た read もその write を待つ | 実測（下記） |
| 入れ子 read での停止 | guard を持ったまま同じ lock の read を要求する。間に write が並ぶと相互待ちになる | 機構は実在。ただし実際のコードで窓は 2 つの read 間の同期処理ぶんのみ（極めて狭い） |

測定（`get_medialist_url_for_timefree` と同じ形・同じ順序をスタブで再現し、`write()` の待ち時間を見た。
multi-thread runtime、`tokio 1.52.3`）:

```console
実際の形（await を同一文の中に置く）:  network= 50ms → write() の待ち 45ms
                                      network=200ms → write() の待ち 195ms
対照群（await を文の外に置く）      :  network= 50ms → write() の待ち   0ms
                                      network=200ms → write() の待ち   0ms
```

再現の最小形（`Auth` は中身は何でもよい。`read` を 3 回取り、1 個目が network await をまたぐ形だけ再現する）:

```rust
// `get_medialist_url_for_timefree` と同じ順序・同じ 1 文
async fn real_order(lock: &RwLock<Auth>, network_ms: u64) -> u32 {
    let url = lock.read().await.lsid
        + {
            let u = nested_reads_like(lock).await;   // 中で read を 2 回（timefree_stream_url 相当）
            tokio::time::sleep(Duration::from_millis(network_ms)).await; // .send().await 相当
            u
        };
    url
}

// client.rs の refresh_auth の write() 相当。待った時間を返す
async fn refresh_write_like(lock: &RwLock<Auth>) -> u64 {
    let started = std::time::Instant::now();
    let mut w = lock.write().await;
    w.lsid += 1;
    started.elapsed().as_millis() as u64
}

// A = real_order を走らせ、5ms 後に B = refresh_write_like を並べる。
// B の待ちは network とほぼ同じになった（50 → 45ms、200 → 195ms）。
```

> 対照として、`sleep` を文の外（`let url = ...;` の後）に置くと待ち時間は 0ms でした（上の対照群）。
> 差を作るのは「同一文の中に await があるか」だけ、つまり一時値の破棄位置だけです。
> この 1 点が、コードを読んでも見落としやすい理由です。

> 「世代が混ざり得る」より、認証の読み取りが HTTP 1 往復ぶん書き込みを止めるほうが実害が大きい。
> しかも `RADYKO_CONCURRENCY` の分だけ同時に起きます。
> `watch` + `current()` は同期関数なので読み取りがロックを取らず、この待ちは原理的に消えます。

- 世代の混在が実際にエラーを起こすかは、radiko が lsid と auth token の組を照合しているかに依存します（未検証の推測）。
  ただし「コードが 3 世代を読み得る」こと自体は事実で、「1 操作は 1 世代」という不変条件は
  `RwLock` では表現できません。
- 入れ子 read の相互待ちは、窓が極小なため実運用では稀と見ています（窓を人工的に開ければ再現しました）。
  断定はしません。どちらの場合でも、読み取りがロックを取らなければ消える問題です。
- したがって Step 9 は「ロックを actor に置き換える」話ではなく、
  guard に値を置かない（読み取りをロックの外へ出す）話です。

---

## 4. Step 9 の実装（詳説）

### 4.1 最初に試したこと、そして失敗した

Step 8 とまったく同じ形を試しました。`mpsc` でコマンドを受け取り、
状態を単独所有する 1 タスクが `handle` で処理する、という形です。

```rust
// 失敗した形（抜粋）
async fn handle(&mut self, command: AuthCommand) {
    let AuthCommand::Refresh(reply) = command;
    self.waiters.push(reply);
    if self.in_flight {
        return; // 既に認証中。この 1 回の結果を全員で待つ「はず」だった
    }

    self.in_flight = true;
    let result = (self.authenticate)().await;   // ← ここで認証を待つ
    self.in_flight = false;
    // waiters に溜まっていた全員へ送る
}
```

単一フライトを検証するテスト（§4.6）は、失敗しました。

```console
assertion `left == right` failed
  left: 5    ← 認証が 5 回走った
 right: 1
```

失敗した理由は、アクターは 1 件のメッセージを最後まで処理するまで次を読まないことです。
`handle` が認証を待っている間、他の 4 件の `Refresh` は channel の中に置かれたままで、
`waiters` には入りません。1 件目が終わった後に読まれた依頼は、また 1 件ずつ処理されます。

つまり `read → modify → write` の直列化（= 取りこぼしの解消）は達成されます。そのうえで、

- 認証は 5 回そのまま走る（束ならない）
- 今は並列に走っている 5 回が逐列に変わるので、むしろ遅くなる

Step 8 の `RecorderState` では、これが問題になりませんでした。
`Add` / `Delete` / `CollectAired` の処理はメモリ上の操作（＋同期 I/O の永続化）だけで、
`await` をまたぐ重い処理を含まない（`handle` は同期関数）ため、
「1 件を最後まで処理する」時間が無視できる長さだったからです。

### 4.1-bis spawn を使った actor なら成立するという反論

「`handle` 内で await するのが悪いだけだ」という反論は正しいです。認証を task に逃がして
actor 本体のコマンド読み取りを止めなければ、依頼は `waiters` に溜まり、単一フライトは成立します。

```rust
// actor のままでも書ける（追加は spawn + 完了の受け取りで 10 行ぶん）
AuthCommand::Refresh(reply) => {
    self.waiters.push(reply);
    if self.in_flight.is_none() {
        self.in_flight = Some(tokio::spawn((self.authenticate)()));   // ← handler を止めない
    }
    // 完了は rx.recv() と同时在に待つ必要がある（select! で 2 系統を受け取る）
}
```

なので、結論は「actor では書けない」ではありません。正確には次の 2 文です。

1. 直列化（取りこぼしの解消）は naive な actor でも `Mutex` でも同じように達成できる。
2. 単一フライトを actor で得るには、task の spawn と `select!` での 2 系統待ち受けが要る。
   `watch` + 世代番号はそれを、タスクも channel もコマンド型も作らずに実現する。

§4.2 で形を選び直したのは「actor が失敗したから仕方なく」ではありません。
同じ保証を、より少ない部品で得られるからです。ここは正直に書いておきます
（ADR の Alternatives にも spawn 版 actor を挙げます）。

> 判断軸が同じでも、形は同じになりません。「書き込み経路を数える」は両方で成り立ちます。
> 違うのは状態の形です。`RecorderState` は逐次的に変わるコレクション（追加・削除・走査）なので
> コマンド channel が合います。`RadikoAuth` は一度にまるごと置き換わる不変値なので、
> コマンドではなく値の配信が合います。
>
> ここが Step 8 と Step 9 を対比させる理由です。パターンを移すのではなく、状態の形から道具を選ぶ。

### 4.2 値の配信（`watch`）と単一フライト（世代番号）

`RadikoAuth` に対する要求は 3 つです。それぞれに合う道具は違います。

| 要求 | 道具 | 選ばないもの |
|---|---|---|
| 読み取りを「現在の 1 世代」で一貫させたい | `watch::Receiver::borrow().clone()`（同期。`await` をまたぐロックがない） | `RwLock`（guard を取り直すと世代が混ざる） |
| 書き込み（refresh）を直列化したい | `tokio::sync::Mutex<()>`（`await` をまたぐので tokio 側。付録 B §4 の「`std` / `tokio` の使い分け」） | `std::sync::Mutex`（guard をまたいで `await` できない） |
| 同時依頼を 1 回の認証に束ねたい | 世代番号の比較（ロックを取る前と後で違えば、自分は認証しない） | naive actor + `waiters`（§4.1 で失敗）。spawn 版は成立するが部品が増える（§4.1-bis） |

`mpsc` も `oneshot` も使いません。コマンドを送りたいのではなく、
現在の値が欲しいだけだからです。[付録 B-2 §6](design-notes-actor.md) が
「配信 vs 一点送り vs 値の共有」で選べと書いた通り、これは最初から値の共有の話でした。

### 4.3 変更後（学習者が書くコード）

`src/radiko/api/auth.rs` に追加する。`auth.rs` の中に置くのが要点です
（`RadikoAuth::init` と `RadikoAuthRef` は `auth` モジュールの private なので、
別ファイルにするとテスト用の擬似コンストラクタを生産コードに足すはめになる）。

```rust
use std::{
    fmt,
    sync::{Arc, atomic::AtomicUsize, atomic::Ordering},
};

use anyhow::Result;
use futures::{FutureExt, future::BoxFuture};
use tokio::sync::{Mutex, watch};

/// 認証を作り直す関数。trait は作らない（本編 §3.5: 具象型・関数・クロージャで足りるなら作らない）。
/// 本番は `RadikoAuth::init` を渡す。テストでは呼び出し回数を数えられる閉包を渡す（§4.6）。
type Authenticate = Box<dyn Fn() -> BoxFuture<'static, Result<RadikoAuth>> + Send + Sync>;

#[derive(Clone)]
pub(in crate::radiko) struct AuthState {
    inner: Arc<AuthStateRef>,
}

struct AuthStateRef {
    sender: watch::Sender<RadikoAuth>,
    current: watch::Receiver<RadikoAuth>,
    // refresh だけを直列化する（await をまたぐので tokio の Mutex）
    refreshing: Mutex<()>,
    // 自分の依頼を待っている間に他が認証したかを見る
    generation: AtomicUsize,
    authenticate: Authenticate,
}

// `Authenticate` は Debug でない。`RadikoClient` の `derive(Debug)` を維持するため
// 手書きで埋める（フィールドを見せない）。ここは実測で出た出費です。
impl fmt::Debug for AuthState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthState").finish_non_exhaustive()
    }
}

impl AuthState {
    pub(in crate::radiko) async fn new(
        credential: Option<RadikoCredential>,
    ) -> anyhow::Result<Self> {
        let initial = RadikoAuth::init(credential.clone()).await?;
        let authenticate: Authenticate = Box::new(move || {
            let credential = credential.clone();
            async move { RadikoAuth::init(credential).await }.boxed()
        });

        Ok(Self::with_authenticator(initial, authenticate))
    }

    fn with_authenticator(initial: RadikoAuth, authenticate: Authenticate) -> Self {
        let (sender, current) = watch::channel(initial);

        Self {
            inner: Arc::new(AuthStateRef {
                sender,
                current,
                refreshing: Mutex::new(()),
                generation: AtomicUsize::new(0),
                authenticate,
            }),
        }
    }

    /// 現在の 1 世代だけを返す。`await` をまたぐロックは不要（内部の同期ロックを一瞬掴むだけ）。
    /// `RadikoAuth` は Arc clone なので、値のコピーは起きない。
    pub(in crate::radiko) fn current(&self) -> RadikoAuth {
        self.inner.current.borrow().clone()
    }

    /// 認証の再取得。同時依頼は 1 回の認証に束ねる（単一フライト）。
    pub(in crate::radiko) async fn refresh(&self) -> anyhow::Result<()> {
        // ロックを取る前の世代を控えておく
        let requested = self.inner.generation.load(Ordering::SeqCst);
        let _guard = self.inner.refreshing.lock().await;

        // 待っている間に他の誰かが認証していたら、自分の認証は不要
        if self.inner.generation.load(Ordering::SeqCst) != requested {
            return Ok(());
        }

        let auth = (self.inner.authenticate)().await?;
        self.inner.sender.send_replace(auth);
        self.inner.generation.fetch_add(1, Ordering::SeqCst);

        Ok(())
    }
}
```

`AuthCommand` も `AuthActor` も現れません。同じ保証を、より少ない部品で得られるからこうしました
（actor のままでも書けます: §4.1-bis）。ただし §3.1 の競合（複数経路からの `read → modify → write`）は消えます。
「状態に触れる経路を 1 本に束ねる」という Step 8 の目的は、
`watch` の送信側 1 個 + `Mutex` 1 個で達成されています。所有は `AuthState` の中に閉じています。

> `tokio::sync::Mutex<()>` は「何も守っていないように」見えますが、役割は明確で、認証の直列化です。
> `RwLock<RadikoAuth>` と違い、guard の中に値がありません。
> 値の読み取りは `watch` が担当し、ロックを通りません。
> 「lock を消す」ことが目的ではなく、guard に値を置かないことが目的です。

### 4.4 読み取り側は「1 操作 = 1 世代」に揃える

`radiko/api/stream.rs` は、guard を取り直さずスナップショット 1 個を引き回します。

```rust
// 変更前（stream.rs の timefree_stream_url）
async fn timefree_stream_url(&self, program_id: ProgramId, seek_start_at: SeekStartAt) -> String {
    let lsid = &self.inner.radiko_auth.read().await.lsid().to_string();
    if self.inner.radiko_auth.read().await.area_free() {   // ← 2 回目の guard
        ...
    }
}

// 変更後
async fn timefree_stream_url(&self, program_id: ProgramId, seek_start_at: SeekStartAt) -> String {
    // 1 回の操作では 1 世代だけ使う（世代の混在を防ぐ）
    let auth = self.inner.auth.current();
    let lsid = auth.lsid().to_string();
    if auth.area_free() {
        ...
    }
}
```

`get_medialist_url_for_timefree`（同ファイル）も `http_client()` を取り直すのではなく同じ `auth` から取ります。`current()` は同期関数なので、`await` をまたぐロックの問題も消えます。

スナップショットが「取り出した瞬間の世代のまま進む」ことは、テストで固定します（§4.6 の 3 本目）。

### 4.5 削除されるもの

| 消えるもの | 理由 |
|---|---|
| `RadikoClient` の `auth_state: Arc<RwLock<RadikoAuth>>` | `AuthState` ハンドルに置き換わる |
| `RadikoClient::refresh_auth` の `read → write` | `self.auth.refresh().await` 1 行になる |
| `RadikoAuth::refresh_auth` | 未使用になる。`#[allow(dead_code)]` を足さない（AGENTS.md の規約） |
| `radiko/` 内の `tokio::sync::RwLock` の import | `grep -rn "RwLock" src/radiko` が 0 件になる |

`radiko.rs` の `test_helper` が持つ `OnceCell<Arc<RwLock<RadikoAuth>>>`（`radiko_auth`）は
`OnceCell<AuthState>` になります。`test_helper::radiko_stream` の
`.await.clone()` は `AuthState: Clone` なのでそのまま通ります。

### 4.6 単一フライトを hermetic に検証する

`init()` はネットワークへ行くので、そのままでは束ねる挙動を検証できません。
`with_authenticator` が認証の作り直しをクロージャで受けているのはこのためです（trait は作っていない）。
テストは `RadikoAuthRef` を直接組めます（同じファイルに置いた利点）。

```rust
// src/radiko/api/auth.rs の #[cfg(test)] mod tests に追加
fn fake_auth(token: &str) -> RadikoAuth {
    RadikoAuth {
        inner: Arc::new(RadikoAuthRef {
            area_id: "13".to_string(),
            area_free: false,
            http_client: RadikoAuthedClient(reqwest::Client::new()),
            auth_token: token.to_string(),
            stream_lsid: "fake-lsid".to_string(),
            credential: None,
        }),
    }
}

fn slow_authenticator(calls: Arc<AtomicUsize>, token: &'static str) -> Authenticate {
    Box::new(move || {
        let calls = Arc::clone(&calls);
        async move {
            calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(50)).await;
            Ok(fake_auth(token))
        }
        .boxed()
    })
}

#[tokio::test]
async fn refresh_deduplicates_concurrent_requests() -> anyhow::Result<()> {
    let calls = Arc::new(AtomicUsize::new(0));
    let state = AuthState::with_authenticator(
        fake_auth("initial"),
        slow_authenticator(Arc::clone(&calls), "refreshed"),
    );

    let mut tasks = Vec::new();
    for _ in 0..5 {
        let state = state.clone();
        tasks.push(tokio::spawn(async move { state.refresh().await }));
    }
    for task in tasks {
        task.await??;
    }

    // 5 件の同時依頼に対して、認証は 1 回だけ走っている
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(state.current().auth_token(), "refreshed");

    Ok(())
}

#[tokio::test]
async fn failed_refresh_keeps_current_generation() -> anyhow::Result<()> {
    let calls = Arc::new(AtomicUsize::new(0));
    let authenticate: Authenticate = {
        let calls = Arc::clone(&calls);
        Box::new(move || {
            let calls = Arc::clone(&calls);
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(50)).await;
                Err(anyhow!("auth2 request failed"))
            }
            .boxed()
        })
    };
    let state = AuthState::with_authenticator(fake_auth("initial"), authenticate);

    let mut tasks = Vec::new();
    for _ in 0..3 {
        let state = state.clone();
        tasks.push(tokio::spawn(async move { state.refresh().await.is_err() }));
    }
    let mut failed = 0;
    for task in tasks {
        if task.await? {
            failed += 1;
        }
    }

    // 失敗は世代を進めない = 全員が自分の依頼として再試行する。
    // これは「失敗したら予約に残しておき次回実行時に処理する」という今の意味と同じ挙動。
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(failed, 3);
    assert_eq!(state.current().auth_token(), "initial");

    Ok(())
}

#[tokio::test]
async fn current_is_a_stable_snapshot() -> anyhow::Result<()> {
    let state = AuthState::with_authenticator(
        fake_auth("generation-a"),
        slow_authenticator(Arc::new(AtomicUsize::new(0)), "unused"),
    );
    let snapshot = state.current();

    state.inner.sender.send_replace(fake_auth("generation-b"));

    // 取り出したスナップショットは古い世代のまま（= 1 操作は 1 世代）
    assert_eq!(snapshot.auth_token(), "generation-a");
    assert_eq!(state.current().auth_token(), "generation-b");

    Ok(())
}
```

3 本とも `#[ignore]` しません（ネットワークを使わない）。
hermetic 基準値は 31 → 34 passed になります。

> 本編 §3.5 の「テストのためだけに trait を作らない」と緊張します。ただし ① 本番の結線は 1 行のクロージャで
> 抽象型を増やしていない、② 単一フライトはネットワークを跨がないと観測できない挙動なので、
> seam を置かない選択は「§4.1 の失敗に気づかないまま採用する」ことになります。
> 実際に §4.1 の失敗はこのテストで見つかりました。この比較を ADR に残してください。

---

## 5. timefree の速度と段の中の並列度

timefree を速くしたいという動機でこの話題に入ったなら、手を入れるべきは段の分離ではなく、
段の内部が直列である点です。
Step 9 の実施対象外ですが、「actor の話」と「並列度の話」を混ぜない例として短く残します。

セグメント取得が 1 件ずつです。

```rust
// src/recording/hls.rs（collect_audio_segments。現行）
for (segment_sequence, segment) in segments {
    let segment_url = segment.uri();
    let processing_sequence = media_sequence + segment_sequence;
    let audio_bytes = self.download_segment(segment_url).await?;   // ← 逐次

    audio_segments.push_segment(AudioSegment::new(processing_sequence, audio_bytes));
}
```

radiko の HLS セグメントは 5 秒です（`recording/hls.rs` 冒頭の MEMO に「5秒の .aac 音声ファイルが
セグメントとして配信されている」とある）。1 時間番組なら 720 個を 1 件ずつ落とします。

そして順序の制約はすでに解かれています。

```rust
// src/media/audio_segments.rs（AudioSegments::flush。現行）
pub fn flush<W: std::io::Write>(mut self, writer: &mut W) -> anyhow::Result<()> {
    self.segments.sort_by_key(|a| a.sequence);   // ← 到着順は元から信用していない
    ...
}
```

`AudioSegment` は `sequence` を持ち、`flush` が並び替えます。つまり到着順は設計上どうでもよく、
`buffer_unordered` を妨げる理由はありません。URL 取得側（`radiko/api/stream.rs` の
`stream_timefree_medialist_urls`）が既に `buffer_unordered` を使っているので、セグメント段だけ使わないのは不整合です。

もう 1 つの誤解を正しておきます。「`buffer_unordered` はストリームが poll されたときだけ内側の future を
進めるので、`stream_timefree_medialist_urls` の `buffer_unordered(2)` は先読みしない」という理解は誤りです。
`futures-util` の `BufferUnordered::poll_next` は最初に `max` まで内側ストリームを poll して future を起動します
（`while in_progress_queue.len() < max`）。つまり `.next()` が呼ばれた時点で 2 本目の URL 取得は
実発火し、こちらがセグメントを処理している間も飛んでいます。

したがって URL 段は `download_timefree_program` と重なって動きます。段の間にパイプライン並列が
「無い」のではなく、URL 段の 2 本ぶんが既に重なっているのです。

> これは §3.3 と同じ種類の落とし穴です。コードを読んだ印象と実行時の同時数は違う。
> 段の数字が何本の I/O になるかは、`poll_next` の実装（= いつ future を起動するか）まで見ないと分かりません。
> 本編 Step 10 で、この同時数を 1 箇所の「予算」で束ねます。

同時実行数は積算になります。`RADYKO_CONCURRENCY`（= 2）は既に 2 段で使い回されています
（`concurrent_timefree_downloads` の呼び出しと `concurrent_timefree_medialist_urls`）。
セグメント段を足すと `program(2) × url(2) × segment(N)` です。N を決める前に、timefree 1 件の実時間を測ってください
（本編 §1.3 原則 2）。`RUST_LOG=info cargo run -- recorder` で `start download timefree` からの差分を見ます。
この積算をどう束ねるかは本編 Step 10 で扱います（[付録 B-4](design-notes-b4.md)）。

> この付録の主張は「timefree を actor にしろ」ではありません。① 段は actor にしない（`Stream` が正しい）。
> ② 同じ経路上に、状態として手を入れるべき箇所が 1 つ残っていた（`RadikoAuth`）。
> ③ 速度は actor の話ではなく、並列度と guard 保持（§3.3 の測定）の話です。混ぜると判断がにぶります。

---

## 6. まとめ

- 段を actor にしない。所有する状態がない。`Stream` + `buffer_unordered` が既にパイプラインの抽象で、
  actor にするとバックプレッシャ・エラー伝播・終了の合図を手で書き直す（§2.3）。
- 競合は実在した。`RadikoAuth` への書き込み経路は 2 本以上、`read → modify → write` を `await` 跨ぎで実行。
  さらに `get_medialist_url_for_timefree` は read を 3 回取り、1 個目が HTTP 1 往復をまたぐ。
  tokio の `RwLock` は write-preferring + FIFO なので、`write()` がその往復ぶん止まる（実測 45ms / 195ms、§3.3）。
  Step 8 の判断軸はアダプタ内部でも成立した。
- しかし actor とは違う形になった。Step 8 の `mpsc` + `oneshot` をそのまま移すと、
  単一フライトのテストが失敗した（§4.1、`left: 5 / right: 1`）。
  アクターは 1 件を最後まで処理するまで次を読まないため、遅い I/O を handler 内で await すると依頼が溜まらない。
  ましてや今は並列の認証が逐列になる。
- 形は状態から選んだ。`RadikoAuth` はまるごと置き換わる不変値なので、
  `watch`（値の配信）+ `Mutex` による直列化 + 世代番号による単一フライトが合った（§4.2）。
  `mpsc` も `oneshot` も使わない。`radiko/` から `RwLock` は完全に消え、読み取りは `await` なしになる。
- 変更は `radiko/` の中に閉じる。`port::RadikoClient` の署名も `recording/` も変わらない。
  Step 2（可視性の最小化）と Step 3-B（`radiko.rs` が 1 関数だけ公開）が効いた実例として、
  検証の `grep -rn "RwLock" src/radiko` が 0 件になることで確認する。
- 速度は別の話。支配的な遅さは `recording/hls.rs` の `collect_audio_segments` のセグメント逐次。順序は `AudioSegments::flush` が
  既に保証しているので `buffer_unordered` の障害はない。ただしこれは actor の話ではない（§5）。

`AppState::config` が `RwLock` のままなのは変わりません（Step 8 / B-2 §2）。
`RadikoAuth` に手を入れるのは「actor を増やす」ためではなく、
書き込みが競合し、かつロックでは表現できない不変条件（1 世代の読み取り）があるからです。
そしてその手入れの形は状態の形から決まります。Step 8 と Step 9 は対になることで、
「軸は同じ・形は違う」を教材にします。

---

## 7. さらに読みたい場合

- [付録 B §4](design-notes.md)：状態の排他制御。判断軸（同時アクセスを先に測る）の原文。
- [付録 B-2](design-notes-actor.md)：`RecorderState` の actor 化（本編 Step 8 の詳説）。§2「対象と非対象」に
  `RadikoAuth` とパイプライン段の扱いを補足した。
- 本編 [`docs/README.md`](../README.md) Step 8（`RecorderState`）と Step 9（`RadikoAuth`）。
  同じ判断軸を、中心側とアダプタ側の両方へ向けた一対として読む。
- 本編 §3.5（境界 trait の置き場所）：クロージャ seam を採用する判断の根拠。
- `tokio::sync` の `mpsc` / `oneshot` / `watch`：§4.1 で役割どおりに使い分けた。
