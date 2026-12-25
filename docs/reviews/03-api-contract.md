# 観点3: API 契約・公開スコープ

> 一覧・総評・重要度サマリ: [README.md](README.md) | 各観点: [01 挙動](01-correctness-behavior.md), [02 並行](02-concurrency-ownership.md), [03 API](03-api-contract.md), [04 設計境界](04-design-boundaries.md), [05 決定論](05-determinism-persistence.md), [06 docs・テスト](06-naming-docs-tests.md), [学習ポイント](99-learning-points.md)

対象: `src/recording/state.rs:85–119`, `src/recording/live.rs:12–46`

この観点で一番大きいのは、`add_reserve_programs` の意味が「予約を追加する」から「追加に成功したものを返す」に変わったことです。Rust ではこのような意味変化が型シグネチャに現れません。同じ `Vec<Program>` を返す関数は「入力そのままを返す」ことも「絞り込んだ結果を返す」ことも、型だけでは区別できません。

---

## F3-1 【P2 / 確信度: 高】 新しい戻り値の契約が doc にもテストにも載っていない

### 現状

```rust
// state.rs:103–106（public）
pub async fn add_reserve_programs(
    &self,
    programs: Vec<Program>,
) -> anyhow::Result<Vec<Program>> {
```

戻すのは「この `HashMap` に新規追加に成功した番組だけ」（`state.rs:177–188`）。この制約を知らない呼び出し元は、自分の持っていた `programs` の側で spawn してしまい、まさに直ったはずの重複バグを戻します。

実際、同じファイル内のテストですら戻り値を捨てています（`state.rs:395`）。

```rust
// 重複した予約情報は登録されない(LFR)
sut.add_reserve_programs(vec![program.clone()]).await?;   // ← 戻り値を見ていない
```

`?` を付けているので `Result` の `#[must_use]` 警告は発火せず、`Vec` だけを、警告を出さずに捨てています。契約の中心にある値はコンパイラの警告でも守られていません。

### なぜ問題か（Rust の仕組み）

- Rust は戻り値を暗黙に捨てられる。`let _ = f();` も `f();`（Result でない限り）も通る。
- `Result` は `#[must_use]` なので「丸ごと無視」は捕まるが、`?` で中の値を取り出したあとにそれを無視する形は捕まらない。
- したがって「戻り値を使わないと誤る」API は、次の 3 つの少なくとも 1 つで守ることになります。（1）doc に書く（2）テストで固定する（3）型で表す。

### 根拠と、ガイドを「そのままは」適用できない点

- 資料 §13「公開 API のドキュメント」: 公開 API には doc comment を付け、`missing_docs` のような lint で検出することを検討する、とされています。強さ: 公開 API に対する規則。
- ただし本リポジトリは doc comment をほぼ置いていません（`RecorderState` / `ReserveProgramUseCase` にも無し）。ガイドとリポジトリ実務の衝突なので、「ガイドにあるから付けろ」とは言い切れません。一方で `AGENTS.md` は「コメント・docs は日本語」を規約にしているので、日本語の短い契約コメントは規約と衝突しません。
- 資料 §14.11 `#[must_use]` on functions を読み替えて適用しても捕捉できないのは、§14.11 自身に「戻り値の型が `#[must_use]`（`Result` が代表例）なら関数に重複して付ける必要なし」と但し書きがあり、関数への `#[must_use]` は async fn の場合 future に付くので、`await` 後の `Vec` を捨てたケースは捕捉されないからです。
- 捕捉したいなら §14.12 の方針で型に付けることになります（例: `#[must_use] struct ReservedBatch(Vec<Program>);`）。ただし newtype は呼び出し側に `.0` / 明示的な変換を増やすので、この規模の application では doc + テストで足りると私は考えます（§3「将来使うかもしれないというだけで抽象化を導入しない」と同じ方向）。

### 変更例（doc は日本語で。未コンパイル）

```rust
/// 未登録の番組だけを `reserved_programs` に追加し、**追加に成功した番組のみ**を返す。
/// 既に予約済みの `ProgramId` は結果に含まれない（呼び出し側は返されたものだけを録音予約してよい）。
/// actor が応答する前に落ちた場合は `Err`。
pub async fn add_reserve_programs(&self, programs: Vec<Program>) -> anyhow::Result<Vec<Program>> {
```

そして既存テストに 1 行足します。守りたいのはこの行です。

```rust
// 重複した予約情報は登録されない(LFR)
let added = sut.add_reserve_programs(vec![program.clone()]).await?;
assert!(added.is_empty(), "既存の ProgramId は追加扱いにならない");
```

### 検証方法

`cargo test`（hermetic で十分。この契約は actor の内部挙動なので radiko API に依存しません）。

---

## F3-2 【P3 / 確信度: 高】 使われなくなった `#[derive(Clone)]` が誤った再利用可能性を示す

`src/recording/live.rs:12`

```rust
#[derive(Clone)]
pub struct ReserveProgramUseCase {
    tx: tokio::sync::mpsc::Sender<ReserveCommand>,
}
```

変更前は `self.clone().spawn_reserve(...)`（`49409ef` の `live.rs:47`）で実際に clone していました。今はどこも clone していません（`ReserveProgramActor` の `#[derive(Clone)]` は `self.clone()` に使われているので不要ではありません。ここは混同しないでください）。

問題は「無駄」だけではありません。`exec` は `self` を消費します（`live.rs:38–41`）。

```rust
pub async fn exec(self, programs: impl AsyncFnOnce() -> anyhow::Result<Vec<Program>>) -> ...
```

`Clone` 可能なハンドル + `self` を消費する 1 回限りメソッド、という組み合わせは、読者に「複数回使えるハンドル」のように見せます。実際には `new` が actor タスクを立てる（`live.rs:25–33`）ので、clone したハンドルを別々に使うと、同一 actor に複数の sender を持つという、そもそも意図されていない形が許されます。

### 根拠

- 資料 §9.1「必要になった段階でトレイト実装を追加する」: application コードでは、必要が明らかになってから実装を追加する方針（ライブラリとは方針が違うと明記）。強さ: アプリでは「強く推奨」側（§3 の分類）。
- 追加コストはほぼゼロ、削除コストもほぼゼロ（呼び出し元が clone していないことは grep で確認済み）。削除を推奨します。

### 変更例

`#[derive(Clone)]` を外す。または（ハンドルを再利用したいなら）`exec(&self, ...)` にして消費をやめ、`Clone` の意味を「同じハンドルを複数箇所で持つ」に限定する。どちらを選んでも契約は決まりますが、`Clone` を残して `self` を消費する形がいちばん曖昧です。

### `#[non_exhaustive]` を適用しなかった判断

資料 §14.9 は公開 enum に `#[non_exhaustive]` を検討せよとしています。この差分では `RecorderCommand` が `pub` からモジュール私有になっています（`state.rs:85`）。私有になった型には `#[non_exhaustive]` は不要で、公開契約そのものを減らす方が効いています。同じく `ReserveCommand`（`live.rs:49`）も私有です。ここは良い判断として維持してください（呼び出し側が match の網羅性を外部から壊せなくなる、という利点もあります）。

---

## F3-3 【P3 / 確信度: 中】 同一失敗の二重処理と、原文を消したエラー生成

`state.rs:107–118`

```rust
let (reply_tx, reply_rx) = oneshot::channel();
if self.tx.send(RecorderCommand::Add(programs, reply_tx)).await.is_err() {
    error!("recorder actor has alredy been dropped");
};
reply_rx.await
    .map_err(|_| anyhow::anyhow!("recorder actor has been dropped while responding"))
```

- send が失敗したとき、`reply_tx` は actor に渡されていないので即座に drop され、続く `reply_rx.await` も失敗します。つまり 1 つの障害に対して log が 1 件 + 戻り値が 1 本（呼び出し側 `live.rs:87–89` がそれをもう一度 log に出す）で、同じ事実が 2 回出ます。
- `map_err(|_| anyhow!(...))` は `oneshot::RecvError` の情報を捨てています。このケースでは捨てても困りませんが、`anyhow::Context` を使う形に統一しておくと、将来 `SendError` に意味を持たせたとき（例: channel 逼迫）に情報を落としません。本リポジトリは `with_context` を使っています（`program/program_id.rs:100–110`, `recording/repository.rs:36–43`）。

もう一点、同じハンドル上の 3 つのメソッドで失敗の扱いが 3 通りになっていることの方が本質です。

| メソッド | send 失敗 | 応答失敗 |
|---|---|---|
| `add_reserve_programs` | log してから応答待ち（結果として Err） | Err を返す |
| `delete_reserved_program` | log のみ | （応答なし） |
| `collect_aired_program_ids` | Err を返す（log なし） | Err を返す |

actor が死んだあとに `Delete` できなかったことは log にしか残らず、`Add` は Err になります。同じ重大度なのに扱いが違う、という状態です。

### 根拠

- 資料 §7.6 Reporting errors: `Option` / `Result` / `panic!` は「呼び出し元が失敗理由を知る必要があるか」という契約で選ぶ。ここは「知らないといけない失敗」なので Result 側で正しい。強さ: 使い分けの原則で、細部の指定はありません。
- 残りは一貫性（プロジェクト内）の指摘です。`docs/README.md` Step 5 の「意図的に残す `let _ =`」（理由つきの表）は `let _ = tx.send(...)` の握りつぶしを「受信側が先に落ちていても、送信失敗は致命ではない」根拠で正当化していますが、あれは detached タスクからのイベント送信の話で、`&self` のハンドルメソッドの話ではありません。だからこの 3 通りの不一致は docs の判断と矛盾しません（= 整理してよい）。

### 変更例

```rust
self.tx.send(RecorderCommand::Add(programs, reply_tx))
    .await
    .context("recorder actor is gone (send)")?;
reply_rx.await.context("recorder actor is gone (respond)")
```

log に出すかどうかは呼び出し側に任せ、ハンドル側は Err だけを返す（1 障害 1 報告）。`Delete` も `pub async fn delete_reserved_program(&self, ...) -> anyhow::Result<()>` にして、呼び出し側（`live.rs:186–189`）で log する、と 3 本が揃います。

（付随: `alredy` のつづりは既存の箇所に 3 つあります（`state.rs:114, 128, 141`）。変更範囲外なので直さなくてもよいですが、触るついでに直すと差分のノイズになります。）

---

## 検討したが指摘にしなかったこと

- `Vec<Program>` を返す形（§7.2 は戻り値でイテレータを推奨する）: §7.2 自身に例外リストがあり、「アプリケーションコードでは、柔軟性や性能面でイテレータの明確な利益がない場合、単純な `Vec<T>` の戻り値を選んで構わない」と明記されています。加えて actor 応答は `oneshot` でタスクをまたいで移動されるため、参照を運べず所有コレクションが必須です。指摘対象にしません。
- `impl AsyncFnOnce() -> anyhow::Result<Vec<Program>>` の引数（`live.rs:40`）: ライブラリなら `IntoIterator` / `impl Into` 系の推奨と関係しそうですが、§3 の方針では application では具体的に選ぶ側です。呼び出し側は 1 箇所（`command/recorder.rs:77–78`）で、lazy に解決したいという目的がコメントで伝わります。ただし `async move ||` を `impl AsyncFnOnce` に渡すこの形は、`AsyncFnOnce` の呼び出し可能性（`async` クロージャの所有権）を読みにくい場所でもあります。これは個人の可読性の話なので、変更指示ではなく学習ポイント（99 の演習 2）に回します。
- `Arc<dyn RadikoClient>` を持つこと（§9.4 ジェネリクス vs `dyn Trait`）: port を跨ぐ境界で `Arc<dyn Trait>` を fn 引数に取る設計は本リポジトリの明示的規約（`AGENTS.md`: Ports on the consumer side, consumed as `Arc<dyn Trait>`）で、パフォーマンスの不利も条件付きです。触りません。
