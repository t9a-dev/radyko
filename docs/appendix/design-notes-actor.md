# 付録 B-2: `RecorderState` を Actor 化するリファクタリングガイド

この付録は本編 `docs/README.md` Step 8「状態の排他制御を対比する（`RecorderState` の Actor 化）」の
詳説版です。本編 Step 8 が推奨手順にしているのは、書き込みが競合する `RecorderState` を actor 化し、
読み手多数の `AppState::config` は `RwLock` のまま残す、という併存です。ここではその実装方法を、
[付録 B](design-notes.md) §4 の判断軸（「同時アクセスがあるかを先に測る」）と対比しながら書き下します。

> 本編 Step 8 は Step 3 で feature-first 化した後の構造
> （`recording/state.rs`・`recording/live.rs`・`recording/timefree.rs`）を前提にしています。この付録の
> コード例は出発点の現行構造（`application/state.rs` 等）をベースに示しますが、移動元・移動先の差だけで
> 論理は同一です。Step 3 を終えている場合はパスを読み替えてください。

---

## 1. なぜ actor 化が「対比」になるか

`Arc<RwLock<T>>` と actor 化は同じ問題（複数タスクからの共有状態アクセス）を違う方向で解決します。

| | ロック（現行） | actor 化 |
|---|---|---|
| 状態の置き方 | 複数タスクが共有し、ロックで「同時に守る」 | 1 タスクだけが所有し、それ以外は触れない |
| 競合の扱い | ロックでブロックして直列化 | 最初から直列（メッセージは逐次処理）なので競合がない |
| 複数タスクの協調 | `RwLock` で読み書きを排他 | コマンド channel（`mpsc`）で操作を送る |
| `read → modify → write` | 割込みで**更新の取りこぼし**が起きる（ロックで防ぐ） | 1 タスク内で完結するので取りこぼしが原理的に起きない |
| 追加コスト | ロックの障害・`await` 跨ぎの注意 | メッセージ型・ループ・request/response の仕組み |

actor 化の本質は「状態に触れる経路を 1 本にする」ことです。付録 B §4 の判断軸
（「同時アクセスがあるかを先に測る」）で言えば、書き込み経路を数えたうえで、「ロックで直列化する」
代わりに「経路を 1 つに束ねる」ことを選び、その実現手段が actor 化です。

## 2. 対象と非対象

- 対象: `RecorderState::reserved_programs`（`Arc<RwLock<HashMap<ProgramId, String>>>`）。
  書き込みが録音完了タスクとタイムフリー完了の 2 つの別タスクに分かれており、これが競合の本命だからです。
- 対象（本編 Step 9 / [付録 B-3](design-notes-b3.md)）: `RadikoAuth`（`Arc<RwLock<RadikoAuth>>`）。
  同じ形（`read → modify → write` を `await` 跨ぎで実行、書き込み経路 2 本以上）が `radiko/` の内部にもあります。
  加えて 1 回の操作で read guard を取り直すため世代が混ざり、これはロックを強化しても直りません。
  ただし actor 化は失敗しました（この付録の形をそのまま移すと、単一フライトが実現しない）。
  値の配信（`watch`）+ 世代番号による単一フライトを選びます（B-3 §4.1〜4.2）。
- 非対象: `AppState::config`（`Arc<RwLock<RadykoConfig>>`）。ループごとの再読込があり読み手が多数で、
  読み取り専用の並行アクセスを 1 タスクへ一本化する利得は薄いため、`RwLock` のままが妥当です。
  ロックと actor 化は「書き込みが競合するか」を測って使い分けます。actor を増やすこと自体が目的に
  なってはいけません。
- 非対象（B-3 §2）: タイムフリー ダウンロードのパイプライン各段。段は所有すべき状態を持たないため、
  actor 化の前提が成り立ちません。`Stream` + `buffer_unordered` が既に Rust の非同期パイプラインです。

## 3. 現在の `RecorderState`（出発点の実測）

```rust
// src/application/state.rs
struct RecorderStateRef {
    reserved_programs: Arc<RwLock<HashMap<ProgramId, String>>>,
    reserved_program_repository: Arc<dyn ReservedProgramRepository>,
}
```

公開操作は 3 つで、うち書き込みが 2 つです。

| 操作 | 種類 | 呼び出し側 |
|---|---|---|
| `collect_aired_program_ids(&self, now)` | 読み（repository 経由） | `DownloadTimeFreeUseCase` |
| `add_reserve_programs(&self, Vec<Program>)` | 書き込み（+ 永続化） | `ReserveProgramUseCase::exec` |
| `delete_reserved_program(&self, ProgramId)` | 書き込み（+ 永続化） | 録音完了タスク / タイムフリー完了 |

`delete_reserved_program` は「削除 → 永続化」を 1 操作で行い、ここに
`read → modify → write` があるため、統合しないまま `Arc<RwLock>` を外すと更新の取りこぼしが起きます。
actor 化はこの「削除 + 永続化」を 1 つのメッセージ処理に束ねて直列化します。

---

## 4. 手順

各手順は本編と同じ順（変更前 → 変更後 → 検証 → チェックポイント → ADR）で進めます。

### 4.1 特性テストで現行挙動を固定する

学習目標: actor 化の前後で「壊れていない」ことを機械的に確認できるようにする。

現状: `RecorderState` には `state.rs` 内の unit test（3 本）がありますが、これらのテストは
repository を直接持つ「同期メソッド」の呼び出しを想定しています。actor 化ではメソッド呼び出しが
async（channel 経由）に変わるので、呼び出し側の形が変わる前に、現在の振る舞いを特性テストで固定します。

予測: `add_reserve_programs` で予約を永続化した後、`collect_aired_program_ids` はどんな番組を返すか。
登録 → 削除 → 一覧、という関係が actor 化後も保たれるべき挙動です。

#### 特性テスト（変更前から存在するものをそのまま維持）

`src/application/state.rs` の `#[cfg(test)] mod tests`（`get_reserved_program_when_exists_file` /
`get_reserved_program_test` / `add_reserve_program_test`）が、まさにこの固定にあたります。
ここでは新規追加は行わず、既存テストの合格を基準値として記録します。

```sh
cargo test 2>&1 | tail -20    # #[ignore] 以外の合格数を確認
cargo clippy --all-targets 2>&1 | grep -c '^warning: '
cargo fmt --all --check
```

- 期待: 31 passed / 21 ignored（本編 Step 0 以降の基準値。この付録は新規テストを足さないので Step 0 の 3 本分を
  `#[ignore]` 以外に維持する）、clippy 警告 0、fmt 差分なし（本編 §2.2 も参照）。

#### チェックポイント

- [ ] 既存の `RecorderState` テストが全通する（`#[ignore]` 以外は 31 passed）
- [ ] 以降の Step で合格数が減ったら、自分の変更が挙動を壊したと分かる

#### ADR に残すこと

- Decision: actor 化前に現行挙動を特性テストで固定する
- Alternatives: テスト無しで書き換える（危険）
- Reconsider when: 挙動（予約の追加・削除・放送済み判定）を変えるとき

---

### 4.2 コマンド enum とアクターハンドルを導入する

学習目標: 「状態を持つタスク」と「それを呼ぶ側（ハンドル）」を分ける形にする。
ハンドルは `Sender` だけを持ち、`Clone` できるようにする。

この Step で変える外部挙動: なし（まだ呼び出し側は従来の `RecorderState::new` を使う）。

予測: アクターハンドルを複数の spawn タスクへ渡すには、`Arc<RecorderState>` の代わりに何を持たせればよいか。

> 答え: `Sender` です。`Clone` できるので、ハンドルを `#[derive(Clone)]` にします。

#### コマンド enum（追加）

状態を直接呼ぶ代わりに、状態が処理する「命令」を enum で表します。読み取りは結果を返すため
request/response にし、そのための応答 channel をメッセージに同梱します。

```rust
// src/application/state.rs（追加）
use tokio::sync::{mpsc, oneshot};

pub enum RecorderCommand {
    /// 予約を追加し、永続化する。
    Add(Vec<Program>),
    /// 1 件削除し、永続化する。
    Delete(ProgramId),
    /// 放送済みの予約 ID を返す（request/response）。
    CollectAired(Option<Zoned>, oneshot::Sender<Vec<ProgramId>>),
}
```

#### アクターハンドルへ変更（変更前 → 変更後）

変更前

```rust
pub struct RecorderState {
    inner: RecorderStateRef,
}
struct RecorderStateRef {
    reserved_programs: Arc<RwLock<HashMap<ProgramId, String>>>,
    reserved_program_repository: Arc<dyn ReservedProgramRepository>,
}
impl RecorderState {
    pub fn new(reserved_program_repository: Arc<dyn ReservedProgramRepository>) -> Self {
        // ... HashMap をロックで包んで保持
    }
}
```

変更後

`RecorderState` はロックではなく `Sender` を持つハンドルになります。`inner` / `RecorderStateRef` と
`RwLock` は消えます。

```rust
#[derive(Clone)]
pub struct RecorderState {
    tx: mpsc::Sender<RecorderCommand>,
}

impl RecorderState {
    pub fn new(reserved_program_repository: Arc<dyn ReservedProgramRepository>) -> Self {
        let (tx, rx) = mpsc::channel(64);
        // 状態を所有するアクター（`RecorderActor`）を spawn する（実装は 4.3）
        RecorderActor::new(reserved_program_repository).spawn(rx);
        Self { tx }
    }
}
```

#### 検証

```sh
cargo check            # まだ generate していない handler のスタブ（todo!() 等）で通る状態
cargo test 2>&1 | tail -5
```

- この時点では呼び出し側（`add_reserve_programs` 等）をまだ生かすため、ハンドルに従来と同じ
  メソッド名を残し、内部で `tx.send(RecorderCommand::...)` する移行用メソッドを一時的に置いても構いません
  （本編 Step 3 の「shim（足場）」と同じ考え方）。最終形は §4.5 で確定します。

#### チェックポイント

- [ ] `RecorderState` が `Clone` 可能なハンドル（`Sender` 保持）になっている
- [ ] コマンドとして `Add` / `Delete` / `CollectAired` が定義されている
- [ ] 読み取り用 request/response（`oneshot`）が用意されている

#### ADR に残すこと

- Decision: 状態は `Sender` 経由のコマンドで操作し、ハンドルを `Clone` にする
- Alternatives: `Arc<Mutex>` のまま（ロック維持）、`watch` / `broadcast`（配信型）／本題は `mpsc` の一点型で十分
- Consequences: 呼び出し側は async、メソッドは `&self` のまま
- Reconsider when: 状態を複数購読者が常時監視するようになったら `watch` を検討

---

### 4.3 アクター（`RecorderActor`）で状態を直接所有する（`RwLock` を消す）

学習目標: `HashMap` を 1 タスクが直接所有し、コマンドを逐次処理する。
ここで初めて `Arc<RwLock<...>>` を削除します。

予測: アクター（`RecorderActor`）は `rx.recv().await` でメッセージを 1 件ずつ取り、`match` で分岐します
（1 件を処理し終わるまでは次のメッセージを読み込みません）。この形にすると、`HashMap` を `RwLock` で
包む必要がなぜなくなるか。

#### アクター（`RecorderActor`）（追加）

```rust
struct RecorderActor {
    reserved_programs: HashMap<ProgramId, String>,  // 単独の所有。ロック不要
    reserved_program_repository: Arc<dyn ReservedProgramRepository>,
}

impl RecorderActor {
    fn new(reserved_program_repository: Arc<dyn ReservedProgramRepository>) -> Self {
        let reserved_programs = HashMap::from_iter(
            reserved_program_repository
                .program_ids()
                .expect("failed load exist reserved_programs_file"),
        );
        Self {
            reserved_programs,
            reserved_program_repository,
        }
    }

    fn spawn(self, rx: mpsc::Receiver<RecorderCommand>) {
        tokio::spawn(async move {
            while let Some(command) = rx.recv().await {
                self.handle(command);
            }
        });
    }

    fn handle(&mut self, command: RecorderCommand) {
        match command {
            RecorderCommand::Add(programs) => {
                for program in programs {
                    self.add_reserve_program(program.program_id(), program.info());
                }
                self.persist();
            }
            RecorderCommand::Delete(program_id) => {
                self.reserved_programs.remove(&program_id);
                self.persist();
            }
            RecorderCommand::CollectAired(now, reply) => {
                let now = now.unwrap_or_else(Utils::now_in_tz_tokyo);
                let aired = self
                    .reserved_programs
                    .iter()
                    .filter(|(program_id, _)| program_id.end_at().date() < now)
                    .map(|(program_id, _)| program_id.clone())
                    .collect();
                // 送信元が見つからなければ（タイムアウト等）無視する
                let _ = reply.send(aired);
            }
        }
    }

    fn add_reserve_program(&mut self, program_id: ProgramId, info: String) {
        self.reserved_programs.insert(program_id, info);
    }

    fn persist(&self) {
        let snapshot =
            self.reserved_programs.clone().into_iter().collect::<Vec<_>>();
        if let Err(e) = self.reserved_program_repository.save(&snapshot) {
            error!("failed persist reserved programs error: {:#?}", e);
        }
    }
}
```

> 「削除 + 永続化」が 1 つの `Delete` 処理に束ねられた点が本質です。§3 で指摘した
> `read → modify → write` の割込みは、`handle` が 1 件のメッセージを最後まで処理するまでは
> 次のメッセージを読み込まないため、起き得ません。RwLock なしで更新の取りこぼしが防げます。

> `CollectAired` の読み出し先は、現行の `collect_aired_program_ids`（repository 経由で
> 毎回ファイルを再読込）から、アクターが所有する in-memory の `reserved_programs` へ変わります。
> アクターは全コマンドを直列に処理して常に最新の状態を保つため、この読み出しは「最新の予約一覧」として
> 正しく、かつ余分なファイル I/O を省けます。これは意図した変更です。改善するのは実行の仕方（ファイルの
> 再読込を省くこと）で、外部挙動と永続化形式は変わりません。もし「永続化ファイルを直接読む」という挙動を
> 固定したいなら、`CollectAired` を repository 経由のままにしてメッセージは使わず、`#[tokio::test]` 側で
> 直接呼ぶ形を検討してください。

#### `std::sync::RwLock` の import を削除

`src/application/state.rs` 冒頭の `use std::sync::{Arc, RwLock};` から `RwLock` を外します
（`AppState::config` で `RwLock` はまだ使うので、`AppState` 側の import は残してよい）。

#### 検証

```sh
cargo test 2>&1 | tail -20
cargo clippy --all-targets 2>&1 | grep -c '^warning: '
cargo fmt --all --check
```

- 期待: `#[ignore]` 以外の unit test が通る（§4.2 で置いた shim 経由で挙動を維持）。
- 変更前の `RecorderState` 内の `#[cfg(test)]` テストも、§4.5 で呼び出し側を async 化するまで
  shim を介して動くようにしておくと安全です。

#### チェックポイント

- [ ] `reserved_programs` が `HashMap` の単独所有になり、`Arc<RwLock>` / `RwLock` が外れた
- [ ] 「削除 + 永続化」が 1 つのコマンド処理に含まれる（取りこぼしが起きない）
- [ ] `collect_aired_program_ids` が request/response で結果を返す

#### ADR に残すこと

- Decision: 状態をアクター（`RecorderActor`）が単独所有し、コマンドを逐次処理してロックを廃止
- Alternatives: `&mut self` の同期メソッドに 1 本化（統合後に成立）、`RwLock` 維持
- Consequences: 非同期の channel が増えるが、競合がなくなる
- Reconsider when: 状態が巨大になりコピーが重い場合や、複数購読の配信が必要になったとき

---

### 4.4 アクターハンドルに公開メソッドを生やす

学習目標: ハンドル `RecorderState` に、呼び出し側から見て分かりやすい async メソッドを用意する。
各メソッドは `Sender` へコマンドを送るだけにします（状態の処理はアクター（`RecorderActor`）が担う）。

#### 変更前（現行の同期メソッド）

```rust
impl RecorderState {
    pub fn collect_aired_program_ids(&self, now: Option<Zoned>) -> anyhow::Result<Vec<ProgramId>> { ... }
    pub fn add_reserve_programs(&self, programs: Vec<Program>) { ... }
    pub fn delete_reserved_program(&self, program_id: ProgramId) { ... }
}
```

#### 変更後（ハンドルの async メソッド）

```rust
impl RecorderState {
    pub async fn add_reserve_programs(&self, programs: Vec<Program>) {
        if self.tx.send(RecorderCommand::Add(programs)).await.is_err() {
            error!("recorder actor has already been dropped");
        }
    }

    pub async fn delete_reserved_program(&self, program_id: ProgramId) {
        if self.tx.send(RecorderCommand::Delete(program_id)).await.is_err() {
            error!("recorder actor has already been dropped");
        }
    }

    pub async fn collect_aired_program_ids(
        &self,
        now: Option<Zoned>,
    ) -> anyhow::Result<Vec<ProgramId>> {
        let (reply, reply_rx) = tokio::sync::oneshot::channel();
        self.tx
            .send(RecorderCommand::CollectAired(now, reply))
            .await
            .map_err(|_| anyhow::anyhow!("recorder actor has already been dropped"))?;
        Ok(reply_rx
            .await
            .map_err(|_| anyhow::anyhow!("recorder actor has been dropped while responding"))?)
    }
}
```

> `send`/`recv` の失敗（`Err`）は「アクターが既に drop 済み」つまり終了後です。呼び出し側は
> `anyhow!` 経由で上位へ伝播させ、永続化できなかったことを把握できます。書き込み系（Add / Delete）は
> 「送れたか」だけを見て、永続化の成功を待たない fire-and-forget です。待つ必要があるなら `oneshot` を
> 送信側のコマンドにも足してください（この題材では送信成功で十分です）。

#### 検証

```sh
cargo test 2>&1 | tail -20
cargo clippy --all-targets 2>&1 | grep -c '^warning: '
cargo fmt --all --check
```

#### チェックポイント

- [ ] `RecorderState` の公開操作が async メソッドとして揃った
- [ ] 読み取りは `oneshot` で結果を返す、書き込みは fire-and-forget、と役割を分けた

#### ADR に残すこと

- Decision: ハンドルの公開メソッドは `Sender` へ送るだけ。読み取りは `oneshot`、書き込みは送信のみ
- Alternatives: 全コマンドを request/response にする（待ちが増え利得が薄い）、`call` ヘルパで統一
- Consequences: 呼び出し側は `await` が必要になる
- Reconsider when: 書き込みの成否を呼び出し側で検証したいときは `oneshot` を追加

---

### 4.5 呼び出し側とテストを async 化する

学習目標: 全呼び出し点（`command` / `usecase` / テスト）を新しい async ハンドル API へ揃える。
ここで「同期メソッド」の移行用 shim を外します。

対象の呼び出し点（実測）:

| ファイル | 使っている操作 |
|---|---|
| `src/application/usecase/reserve_program.rs` | `add_reserve_programs` / `delete_reserved_program` |
| `src/application/usecase/download_timefree.rs` | `collect_aired_program_ids` / `delete_reserved_program` |
| `src/application/state.rs`（unit test） | `add_reserve_programs` / `delete_reserved_program` / `collect_aired_program_ids` |
| `tests/timefree_test.rs` | `add_reserve_programs` |
| `tests/recording_program_test.rs` | `add_reserve_programs`（`ReserveProgramUseCase` 経由） |

#### 4-A. `reserve_program.rs`

`exec` の永続化呼び出しを `await` にします。`spawn_recording_event_handler` は async タスク内で
`delete_reserved_program(...).await` するだけで、`Arc<RwLock>` への依存はありません。

```rust
// 変更前
self.recorder_state.add_reserve_programs(programs.clone());

// 変更後
self.recorder_state.add_reserve_programs(programs.clone()).await;
```

```rust
// spawn_recording_event_handler 内（変更前）
RecordingEvent::Done(program_id) => {
    self.recorder_state.delete_reserved_program(program_id);
}
// 変更後: タスクは async なのでそのまま await できる
RecordingEvent::Done(program_id) => {
    self.recorder_state.delete_reserved_program(program_id).await;
}
```

#### 4-B. `download_timefree.rs`

`collect_aired_program_ids` と `delete_reserved_program` が async になります。`handle_download_result` を
async にし、`exec` から `await` します（`buffer_unordered` 内の async ブロックから `delete` は呼ばれるため、
`delete_reserved_program` の `await` はその async ブロックの中で行います）。

```rust
// 変更前
fn collect_aired_program_ids(&self, now: Option<Zoned>) -> anyhow::Result<Vec<ProgramId>> {
    self.recorder_state.collect_aired_program_ids(now)
}
// 変更後
async fn collect_aired_program_ids(&self, now: Option<Zoned>) -> anyhow::Result<Vec<ProgramId>> {
    self.recorder_state.collect_aired_program_ids(now).await
}
```

```rust
// delete を呼ぶ async ブロックの中（変更前）
Ok(program_id) => self.recorder_state.delete_reserved_program(program_id),
// 変更後
Ok(program_id) => self.recorder_state.delete_reserved_program(program_id).await,
```

#### 4-C. レコーダーループは変更不要

`command/recorder.rs` は `RecorderState::new(...)` と `Arc` で包んで渡すだけなので、ハンドル API の
async 化に伴う変更はありません（`RecorderState` には `Send + Sync` が要るため、`Sender` 保持のハンドルは
それを満たします）。

#### 4-D. テスト

- unit test（`state.rs`）: `RecorderState` 経由の呼び出しを async テスト（`#[tokio::test]`）にし、
  `collect_aired_program_ids` / `add_reserve_programs` / `delete_reserved_program` に `.await` を足します。
  アクター（`RecorderActor`）が spawn されるため、テスト終了時に `RecorderState`（`tx`）が drop されれば
  `rx.recv()` が `None` を返してループが終了します。
- integration test（`tests/*.rs`）: 同様に `.await` を足し、`#[tokio::test]` を維持します。
  `download_timefree_test` / `now_on_air_recording_test` の `add_reserve_programs` 呼び出しに `.await` を追加します。

#### 検証

```sh
cargo test 2>&1 | tail -20
cargo clippy --all-targets 2>&1 | grep -c '^warning: '
cargo fmt --all --check
```

- 期待: `#[ignore]` 以外は 31 passed / 21 ignored（本編 Step 0 以降の基準値）、clippy 警告 0、fmt 差分なし。
- `cargo test -- --include-ignored` は実行しません（radiko Web API に実アクセスし、国外 IP では失敗します。本編 Step 7 と同様）。

#### チェックポイント

- [ ] 全呼び出し点で `.await` が付き、同期メソッドの shim が残っていない
- [ ] `Arc<RwLock<HashMap<...>>>` が `RecorderState` から完全に消えた
- [ ] `#[ignore]` 以外のテストが従来どおり通る

#### ADR に残すこと

- Decision: 呼び出し側を async ハンドル API に統一し、同期 shim を削除
- Alternatives: shim を残す（永続化の非互換が続く）
- Consequences: API が async 化し、テストも `#[tokio::test]` 経由になる
- Reconsider when: 呼び出し側の `await` を待たず一括送りにしたい場合は unbounded channel を再検討

---

## 5. actor 化で変わったこと・変わらないこと

**変わったこと**
- `Arc<RwLock<HashMap<...>>>` が消え、`HashMap` を 1 タスクが単独所有。
- 「削除 + 永続化」の `read → modify → write` が 1 つのコマンド処理に束ねられ、取りこぼしの余地がなくなった。
- 公開 API が async（`mpsc` / `oneshot` 経由）になった。

**変わらないこと**
- 外部挙動（予約の追加・削除・放送済み一覧・永続化ファイルの形式）は不変。
- `AppState::config` は読み手多数のため `RwLock` のまま（本編 Step 8 でも変更しない）。

この違いを説明できるようになることが、付録 B §4 の判断軸（「同時アクセスがあるかを先に測る」）を使う狙いです。
書き込みが競合する状態（`RecorderState`）には、ロックの代わりに actor 化（1 タスク + channel）という
選択肢があります。読み手多数のデータ（`AppState::config`）には、従来どおりロックの方が素直です。
本編 Step 8 の最終形はこの併存を推奨として確立します。

> この軸は中心側にしか通用しないのではありません。本編 Step 9 は同じ軸を `radiko/` の内部
> （`RadikoAuth`）へ向けます。ただし Step 9 は actor にはなりませんでした。
> この付録の形（`mpsc` + `oneshot`）をそのまま移すと単一フライトが実現せず、テストで失敗します。
> `RadikoAuth` はまるごと置き換わる不変値なので、`watch`（値の配信）+ 世代番号による単一フライトを選びます
> （[付録 B-3](design-notes-b3.md) §4.1〜4.2）。軸は同じ、形は状態から選ぶ。
> 逆に「所有する状態を持たない場所」（タイムフリー ダウンロードの各段）には、この軸は適用しません。
> 当てはめると「actor を増やすこと」が目的になります（B-3 §2）。

---

## 6. さらに読みたい場合

- [付録 B §4](design-notes.md)：状態の排他制御。判断軸（同時アクセスを先に測る）の原文。
- 本編 [`docs/README.md`](../README.md) Step 8：この付録の内容を `recording/state.rs` 前提で書き下し、
  `AppState::config`（`RwLock` のまま）との併存を推奨手順にする。Step 1・Step 3 も参照（composition root とモジュール境界）。
- 本編 Step 9 と [付録 B-3](design-notes-b3.md)：同じ判断軸をアダプタ内部（`RadikoAuth`）へ向けた一対。
  そこで形は変わります（actor は不採用）。所有する状態を持たないパイプライン段を actor にしない
  切り分けも、ここで扱う。
- `tokio::sync` の `mpsc` / `oneshot` / `watch` の使い分けは、ロック（付録 B §4）と同じく「配信 vs 一点送り vs 値の共有」で選びます。
  この付録（`RecorderState`）は `mpsc` + `oneshot`、Step 9（`RadikoAuth`）は `watch` + `Mutex` + 世代番号です。
  違いは状態の形から決まります。`RecorderState` の予約一覧は逐次的に変わるコレクション、`RadikoAuth` は
  まるごと置き換わる不変値です（B-3 §1 の表）。
