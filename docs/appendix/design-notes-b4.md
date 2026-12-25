# 付録 B-4: 外向き I/O の同時数を「予算」で束ねる

この付録は本編 `docs/README.md` Step 10「外向き HTTP の同時数を予算で束ねる」の詳説版です。

[付録 B-3](design-notes-b3.md) は状態（複数タスクが同じ値に触る）の話でした。この付録は別の軸
（同時に飛ぶ I/O の本数）の話です。2 つは別物で、混ぜると判断を誤ります。

- 状態の話: 誰が値を所有するか（actor / `watch` / `RwLock`）→ B-2・B-3
- I/O の本数の話: 同時に何本外へ出るか（予算 / セマフォ）→ この付録

> 実測日: 2026-10-12（`BufferUnordered::poll_next` の実装、外向き HTTP 18 箇所、`RADYKO_CONCURRENCY` 3 箇所）。

---

## 1. `buffer_unordered(N)` が制限するもの

その段の「仕事」の数です。外向き I/O の本数ではありません。実装を見れば分かります。

```rust
// futures-util 0.3.32 / src/stream/stream/buffer_unordered.rs の poll_next（抜粋）
fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
    let mut this = self.project();

    // First up, try to spawn off as many futures as possible by filling up
    // our queue of futures.
    while this.in_progress_queue.len() < *this.max {
        match this.stream.as_mut().poll_next(cx) {
            Poll::Ready(Some(fut)) => this.in_progress_queue.push(fut),
            Poll::Ready(None) | Poll::Pending => break,
        }
    }
    // ...続いて in_progress_queue を poll して 1 件返す
}
```

`poll_next` は最初に `max` まで内側ストリームを poll して future を起動します。したがって
`buffer_unordered(2)` は 2 本目を「予約」ではなく**実発火**させます。`buffered`（順序保持版）も
in-flight の上限は同じです。

| 誤解 | 実際 |
|---|---|
| 「`buffer_unordered(N)` で外向き I/O が N 本に収まる」 | 収まるのはその段の future 数。各 future が更に並列を持つと積になる |
| 「`.next()` を呼ぶまで内側は進まない」 | 最初の poll で `max` まで起動するので、2 本目は既に飛んでいる |

> ここはコードを読んだ印象と実行時の同時数が食い違う典型です。段の数字が何本の I/O になるかは、
> `poll_next` の実装（= いつ future を起動するか）まで見ないと分かりません。

## 2. 積算と `min(予算, 段の積)`

radyko の時間のかかる経路は入れ子の段です。

```text
concurrent_timefree_downloads        buffer_unordered(RADYKO_CONCURRENCY)   ← program 段
  └─ download_timefree_program
       ├─ concurrent_timefree_medialist_urls  buffer_unordered(同じ値)      ← URL 段（実発火する）
       └─ collect_audio_segments              for ループ（逐次）            ← segment 段
```

同じ定数を 2 段に使っているため、「世界中で 2 並列」に見えて実際は積になります。

```text
現状:            program 2 × URL 2 × segment 1
segment を 4 に: program 2 × URL 2 × segment 4
```

program 段を `buffered(2)` にしても減りません。段が差し出せる試行数の積と
予算の小さい方が実効値だからです。

```text
実効同時数 = min( 予算 , 段が差し出せる試行数 )
```

| 段の設定 | 実効同時数 | 予算 2 の役割 |
|---|---|---|
| program 2 × URL 2 | 2 | 上限として働く（段が過剰供給） |
| program 2 × URL 1 | 2 | 上限として働く（ちょうど効く） |
| program 1 × URL 1 | 1 | 使われない（飾り） |

> 予算を入れるだけでは足りません。段の数字を全部 1 に潰すと、予算が一度も使われず
> 実効 1 並列に落ちます。予算が実際に機能するには、どこか 1 段が予算以上を差し出せる
> 必要があります。

## 3. 予算の設計

### 3.1 なぜ `reqwest::Client` の設定では足りないか

「クライアント側で同時接続を制限すればよい」はこの repo では成立しません。`reqwest::Client` は
複数箇所で作られており、プール設定はクライアントごとだからです。

| 作られる場所 | 用途 |
|---|---|
| `command/recorder.rs` の `reqwest::Client::new()` | `StreamHandler` に渡す（segment / playlist） |
| `radiko/client.rs` の `build_inner` の `Client::new()` | 番組表・検索 |
| `radiko/api/auth.rs` の `Client::new()` / `Client::builder()`（複数） | 認証（area_id / login / auth1 / auth2 / login_check） |
| `radiko/api/auth.rs` の `reqwest::get` | playerCommon.js |

全体を 1 箇所で束ねるには、クライアントをまたぐ共有の予算が必要です。

### 3.2 形

`src/time.rs` と同じ「機能をまたぐ共有リーフ」として `src/http.rs` を置きます。
完成形のコードは本編 [Step 10-C](../README.md) にあるので、ここでは重複を避けて要点を 3 つ挙げます。

- 予算は `LazyLock<Semaphore>` に `RADYKO_CONCURRENCY` 枚を持たせる（クライアントをまたぐ 1 箇所）。
- 取得は `acquire()`、解放は RAII（`SemaphorePermit` をレスポンス本文の読み終わりまで保持）。
- `acquire_with(&Semaphore)` はセマフォを引数で受け取る形で、テストはグローバルに触らずに検証できる。

`src/lib.rs` に `mod http;` を足します（`mod time;` と同じ公開範囲で crate 全体から見える）。
`in_flight()` は測るための関数です。acquire 直後に `tracing::debug!` で出せば、
「段の数字が実際に何本になったか」を実行時に観察できます。
計測ログを入れないなら `in_flight()` は削除してください（未使用だと `dead_code` 警告が出ます。
`#[allow(dead_code)]` で黙らせないこと）。

### 3.3 不変条件

1. 取得はリクエストの直前、解放はレスポンス本文の読み終わり。
   `.send().await` の後で `.text()` / `.bytes()` も読むので、permit は本文まで保持します。
2. permit を保持したまま別の permit を取得しない。1 タスクが同時に持つのは最大 1 枚。
3. 取得失敗（セマフォ閉鎖）は `anyhow` で伝播する。`unwrap` / `expect` を使わない（AGENTS.md 規約）。
4. `?` による早期 return でも permit は RAII で解放される。

2 が必要なのは、次のデッドロックを防ぐためです。予算が枯渇して止まること自体は正常で、止まるはずのない所で
止まるのがデッドロックです。条件は「permit を持つタスクが、別の permit の解放を待つ」こと。このリポジトリの
当てはめでは、permit は HTTP 交換 1 回の周りだけに取り、その中で別の交換を始めないので循環しません。
逆に言えば、将来この配置を崩すときが最も危ない（入れ子が必要になったら `acquire_many` で外側を 1 枚に束ねる）。

## 4. 外向き HTTP 18 箇所の当てはめ

| ファイル | 箇所 | permit を解放する時点 |
|---|---|---|
| `recording/hls.rs` | `collect_audio_segments`（playlist） | playlist 本文の読み終わり |
| `recording/hls.rs` | `handle_hls_stream`（playlist 再取得） | 同上 |
| `recording/hls.rs` | `download_segment`（segment） | segment 本文の読み終わり |
| `radiko/api/stream.rs` | `get_medialist_url_for_timefree` | master playlist 本文の終わり（エラー分岐で読む本文も内側） |
| `radiko/api/stream.rs` | `get_hls_master_playlist_content_for_live` | 同上 |
| `radiko/api/stream.rs` | `download_playlist_to_tempfile` | 本文の終わり（`#[allow(dead_code)]` の既存債務） |
| `radiko/api/auth.rs` | area_id / auth1 / auth2 | 各レスポンス本文の終わり |
| `radiko/api/auth.rs` | login / login_check | 同上 |
| `radiko/api/auth.rs` | `get_public_auth_key`（`reqwest::get`） | 同上 |
| `radiko/api/program.rs` | 3 箇所 | 同上 |
| `radiko/api/search.rs` | 1 箇所 | 同上 |
| `radiko/api/station.rs` | 2 箇所 | 同上 |

> `download_playlist_to_tempfile` は `#[allow(dead_code)]` で残っている既存の債務です
> （AGENTS.md の「抑制された債務」）。予算を付けるか、この機会に消すかは学習者が判断してください。

## 5. `buffer_unordered` の先読み

「`stream_timefree_medialist_urls` の `buffer_unordered(2)` は先読みしない」という理解は誤りです
（§1 の `poll_next`）。2 本目は実発火するので、URL 段も積算に参加し、予算が必要になります。

## 6. まとめ

- 段の `buffer_unordered(N)` が束ねるのは段の仕事数。I/O の本数ではない。
- 入れ子の段は積算する。program 段を絞っても内側の積は残る。
- 全体を束ねるにはリクエスト単位の共有予算（セマフォ）が要る。`reqwest::Client` は複数作られるため、
  プール設定では全体を束ねられない。
- 予算は「取得は直前・解放は本文の終わり」。保持したまま次の取得をしない。
- 予算を入れたら、段の数字の意味は「パイプライン深さ」に変わる（`min(予算, 段の積)`）。

---

## 7. さらに読みたい場合

- [付録 B-3](design-notes-b3.md)：状態とデータの流れを分ける話（actor をどこで使わないか）。
  §5 に「積算」の観測があります。
- 本編 [`docs/README.md`](../README.md) Step 10：この付録の内容を手順として書き下したもの。
  Step 9（`RadikoAuth`）と同じ経路を、別の軸（I/O の本数）から見ている。
- `futures::StreamExt::buffered` / `buffer_unordered`、`tokio::sync::Semaphore`。
  「何を数えているか」を確かめてから使う。
