# 学習ポイント・演習・未確認事項

> 一覧・総評・重要度サマリ: [README.md](README.md) | 各観点: [01 挙動](01-correctness-behavior.md), [02 並行](02-concurrency-ownership.md), [03 API](03-api-contract.md), [04 設計境界](04-design-boundaries.md), [05 決定論](05-determinism-persistence.md), [06 docs・テスト](06-naming-docs-tests.md), [学習ポイント](99-learning-points.md)

他のレビューにも転用できる判断ルールを、この差分から抽出した順に書いています。各項目の最後に「同じ形」と「演習」へのリンクを置きました。

> 引用している § 番号は、同梱の「Google Rust Style Guide 日本語解説」（原文の逐語訳ではなく、注釈と独自コード例を含む二次資料）のものです。ガイドに条項がない指摘は、本文内で「追加の技術的観点」「プロジェクト規約」「好み」と明示しています。

---

## 1. 「安定ソート」は決定的ではない。決めるのは比較の全順序

`sort_by_key` は安定ソート（同順位を入力順に保つ）ですが、入力が `HashMap` の反復順なら、その同順位もランダムです（`RandomState` はプロセスごとにシードされる）。

- 導けるルール: 出力を固定したいなら、比較で全順序を定める（タイを作らない）。キーの 1 段目だけでは足りない。`sort_unstable_by` に換えても直らない（同順位が不定になるだけ）。
- 同じ形: `insta` スナップショット、`git diff` で追うファイル、`--test-threads=1` で期待するテスト結果、`assert_eq!(order, [...])` のあるテスト。
- 罠: `#[derive(Ord)]` はフィールドの宣言順。タプル newtype の宣言順と、ビジネス上の順序は違うことが多い。
→ 詳細: [観点5 F5-1](05-determinism-persistence.md)

## 2. actor を選ぶ質問は「直列化すべき競合を持つか」

問いは「状態を持つか」ではなく、「直列化すべき競合を持つか」です。このリポジトリは既に、それを 2 回文書化しています（Step 8 = 採用、Step 9 = 試してやめた）。判定は素直にできます。

```text
① 書き込み経路を数える（このコードで何本あるか）
② 1 本なら… actor は直列化を買えない
③ それでも置くなら、置く理由（未来の依頼）を ADR に書く
```

`ReserveProgramActor` のフィールドは全て不変で、書き込み経路は既に `RecorderActor` 1 本です。よって「状態を持たない actor = タスク + channel」という、付録 B-3 §1 の記述がそのまま該当します。

- 同じ形: 「将来の cancel/retry 用に」で増やした単一バリアントの command enum / 「統一的に actor 化しておく」という理由で作った 3 つ目のハンドル。
- 反例（actor が正しいとき）: `RecorderActor::handle` が同期関数のまま `HashMap` を所有し、「削除 + 永続化」を 1 メッセージに束ねている構成（`state.rs:175–193`）。これは維持。
→ 詳細: [観点4 F4-1](04-design-boundaries.md), [観点2 F2-3](02-concurrency-ownership.md)

## 3. 「失敗しうる条件」を持たないエラー処理は読者に嘘をつく

同一タスク内の `oneshot` 往復では、send 失敗も recv 失敗も起きません（`reserve` は両分岐で必ず送り、panic すれば後続行が走らない）。だから `else { error!(...) }` は到達不能です。

- 導けるルール: 「防御」を書いたときは、その分岐に到達する経路を 1 つでもコードで示せるかを確認する。示せなければ、分岐ではなくコメント（または削除）に替える。
- 同じ形: `let _ = tx.send(...)`（相手が同一タスクなら無意味）、`unwrap_or_default()`（入力が常に範囲内）、`if x.is_empty()`（直前に生成した空でない Vec）。
- 注意: `docs/README.md` Step 5 の「意図的に残す `let _ =`」（理由つきの表）は、detached タスクからの `let _ = tx.send(...)` を正当化しています。同じ書き方でも、相手が同一タスクか detached かで正当性が逆になります。
→ 詳細: [観点2 F2-1](02-concurrency-ownership.md)

## 4. `tokio::spawn` は現在 entered の span を引き継がない

`tracing` の span は lexically（guard のスコープで）enter します。別タスクは別の実行フローなので、spawn の時点で span を掴んで future に渡す操作が `.in_current_span()` です。忘れたものは静かに消えます（エラーも警告も出ない）。

- 導けるルール: 「ログの相関」を設計に含めているプロジェクトでは、spawn を増やす / 減らす差分で span 引き継ぎを必ず見る。この repo の既存の形は `hls.rs:205–218` に残っているので、そこが答えになっています。
- 同じ形: `tokio::spawn` を増やしたときの `tracing::Span::current()` が空になる問題、OTel の trace が見えなくなる問題。
- ガイドではない: 資料に条項はありません。追加の技術的観点として扱うのが正確です。
→ 詳細: [観点2 F2-2](02-concurrency-ownership.md)

## 5. 戻り値で契約を変えたら、doc / テスト / 型の 3 種のうち 1 つに載せる

`Result` は `#[must_use]` なので丸ごと無視は警告されますが、`?` で中の値を取り出して捨てると警告は出ません。async fn への `#[must_use]` は future に付くので、なお捕捉できません（§14.11 の但し書きもここをカバーしません）。

- 導けるルール: 「返された方を使わないと誤る」API を作ったら、既存の呼び出し箇所の 1 行目（テストを含む）が使っているか grep する。使っていなければ契約はまだ文書化されていない。
- 同じ形: `Vec` ではなく「追加できた分」を返す変更、`bool` を返す変更（意味が載らない）、`Option` を返す「取れたときだけ実行」系。
→ 詳細: [観点3 F3-1](03-api-contract.md), [観点6 F6-2](06-naming-docs-tests.md)

## 6. 意味を変えた変更と、形を変えた変更を 1 つの差分に混ぜない

この差分を読むのが少し大変だった理由は、「修正」（`state.rs:177–188`）と「再構築」（`live.rs` の actor 化）が同じ範囲に入っていたことです。git 上は別コミット（`3b10b29` と `8627b86`/`e894b49`）ですが、後者の件名が `refactor: .` なので、どの意図で分かれたコミットなのかが履歴から復元できません。

- 導けるルール: リファクタのコミット件名には「何を変えたか」ではなく「何を壊さなかったか」を書く（例: `refactor: 録音予約の fan-out を actor に移す（予約の意味は不変）`）。`docs/` が Step / ADR / チェックポイントの手順で書かれている repo では、コミット件名が ADR の索引になります。
→ 詳細: [観点6 F6-4](06-naming-docs-tests.md)

---

## 演習（考えるための問い。手がかりと判断基準を添えます）

### 演習 1: 順序（観点5）

Q. 「`sort_by_key` を `sort_unstable_by` に変えれば、書き出し順は決まる」という提案があります。本当でしょうか。

*手がかり*: 「決まる」とは、任意の 2 要素の前後関係が比較だけで一意に決まることを指します。キーが 1 段だけなら、同順位がどちらに並ぶかはアルゴリズムの仕事です。

*期待する判断*: 変わりません（それどころか同順位の並びはさらに不定になります）。決めるのは比較の全順序なので、`station_id` などの 2 段目を足したうえで、`sort_by_key` のままでも `sort_unstable_by` でも結果は同じになります。

### 演習 2: 契約の検出（観点3）

Q. `add_reserve_programs` の戻り値を捨てた場合（元の実装に戻る使い方）を、コンパイラか clippy で検出できますか。

*手がかり*: `Result` 自体が `#[must_use]`。`?` は future と `Result` を消費したことになる。関数への `#[must_use]` は async fn では future に付く。

*期待する判断*: 検出できません。捕捉したければ (a) doc に書く、(b) テストで戻り値を assert する、(c) `#[must_use]` を付けた newtype を返す（§14.12 の方針）のいずれかを選び、コストと見合いを決める。この規模の application なら (a)+(b) が妥当、という論じ方ができるはずです。

### 演習 3: actor の寿命と設定（観点4）

Q. 2 つ目の actor を常駐させることにした場合、`output_root_dir: PathBuf` や `recording_duration_buffers` を構築時に値で受け取る設計は、まだ正しいですか。

*手がかり*: daemon loop は毎 tick `reload_config()` を呼んでいます（`command/recorder.rs:53–55`, `state.rs:38–52`）。現在は actor が 1 tick で死ぬので、設定は毎回読み直されています。

*期待する判断*: 常駐させたら壊れます（`radyko.toml` の `output_dir` / `duration_buffer_secs` の変更が反映されなくなる）。常駐 actor に対しては、値を持つのではなく `Arc<AppState>` など経由で読む形に同じ変更で揃えるのが正しい、と判断できることが目標です。「所有する状態」と「握る値の寿命」は同時に決まる、という話です。

### 演習 4: panic と観測（観点2）

Q. `reserve()` が panic した場合、`recording_event_handler` の `error!("reserve actor has been dropped while responding")` が記録されますか。

*手がかり*: panic は unwind します。同一 async ブロックの後続行は走りません。`JoinHandle` は誰も保持していません。

*期待する判断*: 記録されません（unwind すると後続の `await` に到達しない）。panic をログに残したいなら、`JoinHandle` を await して `JoinError` を処理する、または spawn したタスクの外側を `AssertUnwindSafe` + `catch_unwind` で包む、という別の仕組みが必要です。つまり「oneshot のエラー分岐」は panic ハンドルにはなっていません。

---

## 未確認事項・レビュー範囲

**実行していない検証**

- `cargo test -- --include-ignored`（live tier）。radiko の実 API と JP egress に依存するため実行していません。`live.rs` の変更はこの tier でしか走りません（[観点6 F6-2](06-naming-docs-tests.md)）。
- 提案したコードはいずれもコンパイルしていません（コードを変更していないため）。`self: Arc<Self>`、`sort_by` の比較クロージャ、`oneshot` 削除後の `reserve` 戻り値型は、適用時に型エラーが出うる箇所です。
- 永続化ファイルの書き込みコスト、`Zoned` クローンのコストなど、性能の話はすべて未実測です。本文では「測る価値がない規模」という主張しかしていません。
- `RecorderActor::handle` 内の同期ファイル I/O（`state.rs:214`）の実行時影響は測っていません（変更範囲外）。

**仕様として作者の確認が必要な点**

- F1-1: ライブ録音失敗時に再試行しないのは仕様か。仕様なら docs / コメントに契約として残す。
- 7 日窓を過ぎた予約が最終的にどうなるか（ダウンロード失敗 → 削除されず残る、というコードは読みましたが、実行していません）。
- 予約管理ファイルの順序づけは「人が読むため」でよいか（= 総順序まで決めるべきか）。

**このレビューで触らなかった範囲**

- `docs/README.md` 本編の Step 記述、`reviews/` 配下（凍結済み）、`Cargo.lock` の更新（`2526294`）、Docker/CI 設定。
- `expect("config RwLock poisoned")` 系の残存箇所（`command/recorder.rs:74`, `state.rs` 複数）。`AGENTS.md` が Antipattern として debt を記録済みで、この差分は触っていません。資料 §10.1 は「poison された lock の内部データを、検証なしに使うな」という節で、`expect` は「poison したら止める」側なので、この差分の指摘には含めていません。
- `timefree.rs:51–53`（1 tick で 1 結果しか処理しない）は変更範囲外です。ただし F1-1 の「回収経路」に書くなら同時に確認してください。
- `docs/` の記述自体は直していません。この `docs/reviews/` も `AGENTS.md` の STRUCTURE にまだ未記載です（`docs/` の入口を 1 本に揃える運用に触れるので、追加するかどうかは作者の判断にしています）。
