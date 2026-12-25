# 観点4: 設計境界 — 「2 つ目の actor」をどう扱うか

> 一覧・総評・重要度サマリ: [README.md](README.md) | 各観点: [01 挙動](01-correctness-behavior.md), [02 並行](02-concurrency-ownership.md), [03 API](03-api-contract.md), [04 設計境界](04-design-boundaries.md), [05 決定論](05-determinism-persistence.md), [06 docs・テスト](06-naming-docs-tests.md), [学習ポイント](99-learning-points.md)

対象: `src/recording/live.rs:12–113`, `src/command/recorder.rs:65–86`

この観点の論点は 1 つに集約されます。`ReserveProgramActor` は状態を所有していません。そしてこのリポジトリには、まさにその判断のために書かれた表が既にあります。

---

## F4-1 【P2 / 確信度: 事実=高、結論は作者判断】 状態を所有しない actor が 2 つ目になった

### 現状（フィールドを実際に見る）

```rust
// live.rs:53–63
#[derive(Clone)]
struct ReserveProgramActor {
    inner: Arc<ReserveProgramActorRef>,
}
struct ReserveProgramActorRef {
    radiko_client: Arc<dyn RadikoClient>,          // 外部 port（状態は自分の内側にない）
    recorder_state: Arc<RecorderState>,            // 状態は“向こう”の actor が所有
    http_client: reqwest::Client,                  // 共有クライアント
    output_root_dir: PathBuf,                      // 不変の設定値
    recording_duration_buffers: RecordingDurationBuffers, // 不変の設定値
}
```

書き換えられるフィールドは 1 つもありません。すべての可変状態は `RecorderState` の中の actor（`reserved_programs: HashMap`）と、ディスク上のファイルの側にあります。

`handle` の仕事は「依頼を受けて → `RecorderState` に尋ねて → 追加できたものを spawn する」（`live.rs:94–113`）だけです。

### リポジトリ自身の判断軸と衝突している

[付録 B-3 §1](../appendix/design-notes-b3.md)（`docs/appendix/design-notes-b3.md:40–47`）には、こう書かれています。

> | 状態の形 | 合う道具 |
> | 逐次的に変わるコレクション（追加・削除・走査） | actor（`mpsc` コマンド + `oneshot` 応答） |
>
> 状態を持たない段を actor にすると「状態を持たない actor」= タスク + channel になります。

`docs/README.md` §1.1（目指す構成）の「状態の排他」の行も「書き込み競合する `RecorderState` は actor 化（Step 8）。`RadikoAuth` は actor を試して失敗し、`watch` + 単一フライトを選んだ（Step 9）」と、actor を使った／使わなかった判断を対で記録する運用になっています。今回の変更はその記録のない 3 つ目の actor です。

外側から見る限り、この actor が今得ているものはありません。

| actor が与えうるもの | このケースでの実態 |
|---|---|
| 直列化（読み取り→更新→書き込みの取りこぼし防止） | 既に `RecorderActor` 側で達成済み（`state.rs:177–188`）。`Add` を直列化する必要は現状ない |
| 背圧（bounded channel） | 送るのは 1 回 1 メッセージだけ（`live.rs:43`）。しかも毎 tick 新たに作られる（`command/recorder.rs:66–73`）ので、キューの深さは常に 0 か 1。逼迫しない |
| 将来の依頼（Cancel, Retry…） | 依頼を出す側も、enum の他のバリアントも存在しない（`live.rs:49–51` は単一バリアント） |
| タスクの寿命管理 | `spawn` の `JoinHandle` は捨てられ（`live.rs:84–92`）、`exec` が `self` を消費して sender を drop した時点で actor も終わる。寿命は 1 度 `Add` を処理する間だけ |

コストの話ではありません。tick は既定 3600 秒（`src/config.rs:25`）なので、タスク + チャネルを 1 時間に 1 本作る費用は無視できます。問題は概念のコストです。「radyko には actor が 2 つある。片方は状態を持たない。なぜだ？」と次回読者が立ち止まる、ということです。

参考（この変更の歴史）: `ReserveProgramActor` は `8627b86` / `e894b49`（いずれも件名が `refactor: .`）で入っており、重複修正（`3b10b29`）はその後です。つまり「形を先に作った → 修正は別の所に入った」という経過が git 側から読めます。形が必要性より先に存在していると自覚しておくと、今回のレビューにも、将来の自分が読み直すときにも役立ちます。

### 根拠

- プロジェクト自身の docs（付録 B-3 §1 / README の状態の排他表）。上の表の通り、この repo はこの軸を明示的に文書化しています。
- 資料 §3「状況に応じて API 設計規則を適用する」の中心命題である「将来使うかもしれないというだけで、ジェネリクスや抽象化を導入するべきではない」は、原文では API の汎用化についての節です。構造的抽象化への直接の適用は類推であることを明示します（§3 は application code に対して「強く推奨」側）。
- ガイドに「actor を増やしてはいけない」という条項はありません。この指摘はガイド由来ではありません。

### 2 つの選択肢

どちらを選んでも構いません。選んだほうで揃っていればよいのです。

(A) 2 つ目の actor を外す（差分としては、修正 + docs 追随だけが残り、最小になります）

```rust
pub async fn exec(
    self,
    programs: impl AsyncFnOnce() -> anyhow::Result<Vec<Program>>,
) -> anyhow::Result<()> {
    let programs = programs().await?;
    let added = self.recorder_state.add_reserve_programs(programs).await?;
    for program in added {
        let this = Arc::clone(&self.inner);        // inner は Arc<…> で構わない
        tokio::spawn(async move { /* 待機 → 録音 → 後始末 */ });
    }
    Ok(())
}
```

「spawn する場所が `exec` の中か actor の中か」の違いだけで、録音の遅延実行は `tokio::spawn` が既に担っています。修正の本質（`state.rs:177–188`）には一切触れません。

(B) actor を残すなら、所有させる状態を 1 つ与えるか、ADR を書く

- ADR-011 として `docs/decisions.md` に「ライブ予約の fan-out を actor にした理由 / 選ばなかった代替（`exec` 内 spawn）/ 再検討条件」を 1 本。付録 B-3 の表に「所有状態なしの actor をあえて置いたケース」行を足す。
- または、本当に状態を持たせる。自然な候補は予約 fan-out の同時数（F4-1 の表の「背圧」を実際に働かせる）または録音中セットです。後者は F1-1 の再試行設計と直結します（「ライブ中に再試行する」を作るなら、その `running` 集合こそが actor の所有すべき状態になる）。

私が推すのは (A) です（F1-1 で「ライブ再試行はしない」で合意するなら、所有すべき状態は残りません）。ただし F1-1 で再試行を仕様に入れると決めたなら (B) が正しくなります。この 2 つの決定は独立でないので、まとめて決めてください。

### 検証方法

(A) を選んだ場合は、既存テスト（`tests/recording_program_test.rs` の ignored テスト + hermetic tier）がそのまま通るはずです。`exec` のシグネチャが変わらないため、呼び出し側とテストの変更はゼロで済むのが (A) の利点の一部です（未実行。コードを変更していないため）。

---

## F4-2 【P3 / 確信度: 高】 `Actor` + `ActorRef` の二重構造は 1 つにできる

`live.rs:53–63` の 2 構造は「ハンドルは軽く clone できて、実体は `Arc` で共有する」という Akka 由来の形をなぞっています。Rust では同じことが 1 構造 + `Arc<Self>` で書けます。

```rust
struct ReserveActor {
    radiko_client: Arc<dyn RadikoClient>,
    recorder_state: Arc<RecorderState>,
    http_client: reqwest::Client,
    output_root_dir: PathBuf,
    recording_duration_buffers: RecordingDurationBuffers,
}

impl ReserveActor {
    fn spawn(self: Arc<Self>, mut rx: mpsc::Receiver<ReserveCommand>) {
        tokio::spawn(async move {
            while let Some(command) = rx.recv().await {
                if let Err(e) = self.handle(command).await { error!("{e:#?}"); }
            }
        });
    }

    async fn handle(&self, command: ReserveCommand) -> anyhow::Result<()> {
        // fan-out: let this = Arc::clone(&self); tokio::spawn(async move { … });
    }
}
```

`self: Arc<Self>` をレシーバーにするメソッドは安定版の言語機能です（`Arc<Self>` receiver）。これで構造体 1 つと名前 1 つが減り、`inner.` が消えて 1 段読みやすくなります。

これは「`Arc` を使うな」という指摘ではありません。資料 §6.1 は共有所有権を安易に選ぶな、という節ですが、ここでは各 spawn タスクが `'static` の依存を必要とするので、所有権の共有は正当です。§6.1 の例外に該当します。論点は「ラッパが 2 重になっていること」だけです。

未確認事項: 上のコードはコンパイルを確認していません（コードを変更していないため）。`handle` を `&self` で呼ぶ形に直す必要があるので、適用時はそこを確認してください。

---

## F4-3 【P3 / 確信度: 高】 単一バリアントの `enum` + `match` は、actor を採らないなら不要

`live.rs:49–51`

```rust
enum ReserveCommand {
    Add(Vec<Program>),
}
```

`handle` の `match command { ReserveCommand::Add(programs) => { … } }`（`live.rs:94–113`）は、バリアント 1 つに対して網羅 match を書いています。actor を残すなら（= 選択肢 B）、近い将来来る依頼の場所として置く意味がありますが、その場合は ADR に「どんな依頼を置く予定か」を書いてください。予定がないなら、`enum` も `match` も含めて F4-1 の (A) で消えます。

なお、`RecorderCommand`（`state.rs:85–89`）は 3 バリアントあり、こちら側の match は正当です。同じファイル群で「正当な actor」と「状態を持たない actor」が並んだとき、読者は区別できません。ここが F4-1 の実害のある部分です。

---

## F4-4 【維持すべき良い判断】 設定値を `exec` ではなく構築時に受け取る形にした

`command/recorder.rs:66–73` で `output_dir()` と `recording_duration_buffers()` を `new` に移し、`exec` の引数を減らしています。良い点:

- `exec(programs)` の意味が「この解決関数で予約を作る」に収まり、テストと呼び出しが単純になった（`tests/recording_program_test.rs:45–62` の diff はこの改善そのものです）。
- 設定スナップショットが一度だけ読まれて、以後は不変になります（`AppState::recording_duration_buffers()` は `RwLock` を読むので、読取回数が減る）。[付録 B-3 §3.3](../appendix/design-notes-b3.md) が「guard を取り直す回数」「await をまたぐ保持」として測定例を挙げているのと同じ種類の論点です（B-3 は `RadikoAuth` の `tokio::RwLock` の話で、`config` の `std::sync::RwLock` は Step 8 で据え置きとされている対象。混同しないよう注記します）。

ただし条件が 1 つあります。現在この actor は 1 tick で死ぬので、設定が古くなる問題はありません（毎 tick `new` されるので `reload_config`（`state.rs:38–52`）は効き続けます。コードで確認済み）。F4-1 で (B) を選んで actor を常駐させるなら、この構築時注入は「1 時間以上の寿命で設定を固定する」意味に変わります。そのときは `PathBuf` / `RecordingDurationBuffers` を値で持つのをやめ、`Arc<AppState>` 経由で読む形に同時に直す必要があります。この 2 つの変更はセットで考えてください（「actor を常駐させる」と「値を構築時に握る」は矛盾する設計です）。
