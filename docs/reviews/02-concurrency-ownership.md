# 観点2: 並行処理・所有権・観測性

> 一覧・総評・重要度サマリ: [README.md](README.md) | 各観点: [01 挙動](01-correctness-behavior.md), [02 並行](02-concurrency-ownership.md), [03 API](03-api-contract.md), [04 設計境界](04-design-boundaries.md), [05 決定論](05-determinism-persistence.md), [06 docs・テスト](06-naming-docs-tests.md), [学習ポイント](99-learning-points.md)

対象: `src/recording/live.rs:12–113, 141–198`, `src/recording/state.rs:103–119, 148–175`

この差分の並行処理の変更は 2 本です。

1. 番組ごとの録音開始を spawn する場所（`exec` 直下 → 新 actor の `handle` 直下）
2. 録音結果の集約方法（共有 mpsc + 常駐リーダー → 番組ごとに oneshot + 同一タスク内で後始末）

2 本目の方向は正しいです。ただし実装が 1 段ぶん余計に間接化していて、その余分な段のせいで到達不能なコードが生まれています。

---

## F2-1 【P2 / 確信度: 高】 同一タスク内の oneshot 往復と、到達不能なエラー分岐

### 現状（`live.rs:102–109`）

```rust
for program in added_programs {
    let this = self.clone();
    tokio::spawn(async move {
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        this.reserve(program, reply_tx).await;      // 中で reply_tx を send して返る
        this.recording_event_handler(reply_rx).await; // すぐそこで受け取る
    });
}
```

`reserve` は send 側の両分岐で必ず送ります（`live.rs:141–149`）:

```rust
match self.start_live_recording(program).await {
    Ok(_) => { let _ = tx.send(RecordingEvent::Done(program_id)); }
    Err(e) => { let _ = tx.send(RecordingEvent::Fail(program_id)); }
};
```

### なぜこれが部品過多なのか（Rust の制御フローの話）

`reserve` と `recording_event_handler` は同じ async タスクの、連続した 2 行です。生産者と消費者が同じタスクにいるので、チャネルは値を待つためではなく、同じタスク内で値を渡す経路を作るためにだけ使われています。

結果として、次の 2 か所が到達不能になります。

```rust
// live.rs:178–182
async fn recording_event_handler(&self, rx: oneshot::Receiver<RecordingEvent>) {
    let Ok(event) = rx.await else {
        error!("reserve actor has been dropped while responding"); // ← ここに来られない
        return;
    };
```

- `rx.await` が `Err` になるのは send 側が drop されたときだけ。`reserve` は early return を持たず、両分岐で send します。`reserve` が panic で unwind したなら、そもそも次行の `recording_event_handler` が呼ばれません（async ブロックごと unwind する）。つまり `else` 節は通常制御フローで到達しません。
- 同様に `let _ = tx.send(...)` の `SendError` も、受信側が同じタスクに生きている限り発生しません。

「失敗したときのために書いておく」コードが、失敗しうる条件を持っていないとき、それは可読性に貢献しません。その代わりに「ここには失敗があるはずだ」という誤ったシグナルを読者に送ります。

### 根拠

- 主として Rust の制御フローから確認できる事実（コードを読めば決まる）。
- ガイドの近い条項は資料 §7.6（`Option` / `Result` / `panic!` は契約で選ぶ）で、「起こり得ない失敗のための API」を作らないという方向です。§3「将来使うかもしれないというだけで抽象化を導入しない」とも同じ判断軸です。ただしこれは § 引用というより判断軸の一致として読んでください。

### 変更例（挙動を変えない最小形。コンパイルは未確認です）

`reserve` に結果を返させ、呼び出しタスクで素直に match します。

```rust
for program in added_programs {
    let this = self.clone();
    tokio::spawn(async move {
        let program_id = program.program_id();
        match this.start_live_recording_at(program).await {
            Ok(()) => this.handle_recorded(program_id).await,
            Err(e) => this.handle_record_failed(program_id, &e).await,
        }
    });
}
```

`reserve()` は「待機 → auth refresh → ディレクトリ作成 → 録音」の `anyhow::Result<()>` を返し、`RecordingEvent` と `oneshot` は不要になります。`RecordingEvent` への参照は定義元（`src/recording/event.rs:3`）と `live.rs` だけであることを grep で確認済みなので、この置換をすると `src/recording/event.rs` は未使用になります。ただし `src/recording.rs:3` の `pub mod event;` を消すのは公開モジュールの削除になるので、同じコミットでやる必要はありません（まず live.rs から段階的に外す）。

### この形を残すべき条件

- 録音本体を別タスクにしたい（例: 録音中に UI/制御コマンドを止めない、または `JoinHandle` を保持して cancel したい）→ oneshot は正当です。
- 複数の生産者から一つの後始末経路に集約したい → mpsc が正当です（この変更で削除された方です。F2-3 参照）。
- 「予約」と「録音後の後始末」を別々に失敗させたい、という仕様上の理由がある → 分ける意味がありますが、F1-1 の契約（失敗を再試行しない）と併せて書く必要があります。

### 検証方法

- 到達不能分岐の実証: 該当 `error!` にマーカーを付けて live tier（`now_on_air_recording_test`）を走らせても出ない、という確認はできますが、そもそも live tier は JP egress が必要です。現実的には、panic を起こすコードを追加してログが出ないことを見れば確認できます（出ないなら分岐は死んでいる）。
- 置換後: 録音成功時に `delete_reserved_program` が 1 回走ることを確認するテスト（予約ファイルが空になることを assert する）が最小です。

---

## F2-2 【P2 / 確信度: 高】 `.in_current_span()` が消えて spawn に span が継承されない

### 現状

変更前（`49409ef` の `live.rs`）は、予約 spawn を必ず span 付きで立てていました。

```rust
tokio::spawn(
    async move { /* 待機 → 録音 → tx.send */ }
    .in_current_span(),
);
```

今回の書き換えで `in_current_span` と `tracing::Instrument` の import が消え、spawn は素の `async move` ブロックになりました（`live.rs:104–108`）。

同じリポジトリの `src/recording/hls.rs:205–218` は今も `.in_current_span()` を使っています。

```rust
tokio::spawn(
    async move { /* handle_hls_stream */ }
    .in_current_span(),
);
```

### なぜ問題か（Rust / tracing の仕組み）

`tracing` の span 進入は lexical（スコープ付き guard）です。`tokio::spawn` は新しいタスクを作るだけで、呼び出し側の「現在 entered な span」を自動的に引き継ぎません。これは Rust の言語仕様ではなく tracing の設計ですが、tokio を使う限り明示的に取りに行くしかない動作です。そのため `.in_current_span()`（= spawn した時点の現在 span のクローンを future に付ける adapter）がこの repo のイディオムになっていました。

喪失するもの:

- `#[tracing::instrument(name = "cli_command_recorder")]`（`command/recorder.rs:14`）配下に集約されていた、「どの tick が予約した番組の録音か」の相関。ログの span フィールドに出なくなり、OTel/Jaeger 側でも parent が繋がらなくなります（`telemetry.rs` の OTLP 設定が生きている場合）。
- 実用上、この repo の OTel は実験的（`AGENTS.md`: README 未記載、tracer provider は flush されず drop）なので、実害が一番大きいのはテキストログの span 相関です。録音は長時間タスクなので、ログを時系列で追うときに「この録音はどの予約サイクル由来か」が切れます。

### 根拠

追加の技術的観点（ガイドに条項なし）+ プロジェクト内の一貫性。`hls.rs` と `live.rs` で同じ spawn パターンなのに一方だけ span を継承していない、という形で、コードから確認できます。

### 変更例（2 択。どちらも未コンパイル）

(a) 従来どおり継承させる（差分最小）:

```rust
use tracing::Instrument;
// ...
tokio::spawn(
    async move { /* reserve → 後始末 */ }
    .in_current_span(),
);
```

(b) むしろ構造化する（この変更で取得済みの `program_id` を field に載せる。運用ログとしては (b) のほうが有用です）:

```rust
tokio::spawn(
    async move { /* ... */ }
    .instrument(tracing::info_span!("live_record", %program_id, station = %program_id.station_id())),
);
```

どちらを選ぶにせよ、hls.rs と同じ型（`Instrument`）で揃えることが一貫性の面で大事です。

### 検証方法

`RUST_LOG=info cargo run -- recorder` を数分走らせて、録音開始ログの span が `cli_command_recorder` 配下になっているか（または `live_record` span になっているか）を `tracing_subscriber` の fmt 出力で確認できます。live 経路なので、これは hermetic CI では確認できません（= 観点6 F6-2 の理由と同じ）。

---

## F2-3 【維持すべき良い判断】 3 点

### (1) 共有 mpsc fan-in と常駐リーダーの削除

変更前は 1 回の `exec` につき `mpsc::channel(100)` を作り、単一の `spawn_recording_event_handler` が順に処理していました。この形には次の性質があります。

- 容量 100 を超える完了が一度に来ると send 側が待たされる（録音完了直後という、いちばん止まりたくない箇所で）
- 1 つの後始末タスクが全番組の直列ボトルネックになる（ある番組の `delete_reserved_program` = ファイル書き込みの最中、他の完了が待つ）
- 「リーダーが死ぬと send 側は失敗するが、その失敗を握りつぶしている」（`let _ = tx.send(...)`）

番組ごとに oneshot + 同一タスク後始末へ換えたことで、この 3 つは消えました。この部分の設計判断は妥当です（残った問題は F2-1 の「同じタスク内なのに oneshot を経由する」だけです）。

### (2) 直列化の場所が正しい（F1-1 と同じ論点）

「1 番組 1 予約」という不変条件を、それを保持する唯一の所有者（`RecorderActor`）のメッセージ処理 1 本に閉じ込めています。`insert` は 1 回の探索で前値を返すので、`contains_key` → `insert` の 2 段より正しく、また速い（二重探索がない）。これは良い変更です。維持してください。

### (3) actor 間の待ち受けに循環が無い

- `ReserveProgramActor::handle`（async）は `RecorderState` に依頼して応答を await します（`live.rs:97–101`）。
- `RecorderActor::spawn` / `handle` は同期関数です（`state.rs:167–175`: `fn handle(&mut self, command: RecorderCommand)`）。

`RecorderActor` が同期である限り、向こうから `ReserveProgramActor` を await することはコンパイル上起こり得ません。つまり現状、デッドロックの循環は存在せず、その理由は型で担保されています。

将来 `RecorderActor::handle` を async にする（例: 永続化を `spawn_blocking` に逃がす等）ときは、次の不変条件を意識してください。「A が B に依頼して応答を待つ間、B（または B 経由の誰か）が A に依頼して応答を待つと詰まる」。channel 容量（両方 64）を超えると send 側も詰まるので、循環が入ると panic ではなくハングとして現れるのが厄介です。

（付随する既存論点: `RecorderActor::handle` 内の `persist()` は同期ファイル I/O です（`state.rs:214`）。async 実行器のワーカースレッドを塞ぎます。ファイルは小さく更新頻度も低いので実害は出ていませんが、actor を async にしない判断とセットで覚えておくと、次に拡張するときの判断材料になります。変更範囲外・未実測です。）

## F2-4 【P3・変更前と同じ】 detached spawn の JoinHandle を捨てている

`tokio::spawn(...)` の `JoinHandle` を誰も保持していません。帰結:

- `reserve` / `start_live_recording` 内で panic が起きると、panic hook が stderr に出すだけで、tracing のログにも OTel にも残りません（F2-1 の oneshot 分岐は panic 時には実行されないので、これを catch しているわけではありません）
- プロセス終了時に走っている録音を drain しません（graceful shutdown は今のところ無い設計）

変更前も同じ形なので、この差分で壊ったものではありません。直すなら「F2-1 で `reserve` に Result を返させた上で、JoinHandle を保持して `JoinError` を log する」が 1 段で済みます。

## F2-5 【P3・変更前と同じ】 番組数ぶん spawn に上限が無い

`handle` は added_programs の数ぶんタスクを立て、それぞれが `refresh_auth` / `media_playlist_url_for_live` / HLS 取得と外向き HTTP を叩きます。docs/README.md の Step 10 / 付録 B-4 が扱う「外向き I/O の予算」の話は、ライブ側はまだ対象外です（Step 10 は未実施）。この差分で悪化したわけではありませんが、付録 B-4 の表（「ライブ録音（spawn されたタスク）… 予約した番組数ぶん」）に該当するので、Step 10 を実施するならライブ経路も含めて予算を設計すると整合します。
