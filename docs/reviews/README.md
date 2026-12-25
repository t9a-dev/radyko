# レビュー結果: `review/llm-feedback-refinement`（録音予約の actor 化と重複予約修正）

Google Rust Style Guide の日本語解説（注釈と独自コード例を含む二次資料）を基準にした、学習重視のレビューです。
リポジトリのコードは一切変更していません（読みながら自分でリファクタリングするための資料）。

- 対象範囲: `49409ef`（`AGENTS.md` が基準にしたコミット）→ `fc1a187`（現在の HEAD）の差分のうちコード部分
  - `src/recording/live.rs`（実質書き換え）
  - `src/recording/state.rs`（`Add` の応答化・重複除外・永続化順）
  - `src/command/recorder.rs`（呼び出し側の追随）
  - `tests/recording_program_test.rs` / `tests/timefree_test.rs`
  - `docs/` の変更そのものではなく、コード変更と docs の整合だけを観点6で扱います
- 主たる変更の狙い（コミットメッセージからの読み取り）
  1. `3b10b29` 重複して録音予約が設定される不具合の修正
  2. `8627b86` / `e894b49`（件名が `refactor: .`）、`ReserveProgramUseCase` の actor 化
  3. `f310f63` 録音予約管理ファイルの書き出し順を放送開始日時でソート
- 前提（スコープ宣言）
  - 通常の Cargo application（`library` ではない）。非同期ランタイムは tokio。`[chrome]` / `[Fuchsia]` 限定の規則は持ち込みません（資料 §1.1 / §3 / §10.2 / §10.3）。
  - リポジトリ固有の規約は `AGENTS.md` と `docs/` を優先して適用します。ガイドと衝突した箇所は「衝突」として明示します。
  - 「ガイド由来の指摘」「Rust 言語・ランタイムの動作として確認した事実」「追加の技術的観点（ガイドに該当なし）」「好み」を各指摘で区別しています。
- 配置について: `docs/` は単一入口（`docs/README.md`）+ `appendix/` という運用ですが、レビュー結果を docs 配下に置くことにしたため `docs/reviews/` に分離しました。`AGENTS.md` と `docs/README.md` は更新していません（入口を増やすかどうかは作者の判断です）。

---

## 1. 総評

変更の中心にある重複予約の修正は、正しい場所に入っています。
「同じ `ProgramId` を 2 回登録しない」という不変条件は、その `HashMap` を唯一所有する `RecorderActor` のメッセージ処理の中でしか表現できません。呼び出し側に「まだ登録されていないか」を問い合わせさせると、問い合わせと登録の間に別のタスクが割り込んで取りこぼすためです（付録 B-2 [design-notes-actor.md §3](../appendix/design-notes-actor.md) が実測している「削除 + 永続化を 1 つのメッセージ処理に束ねる」という理屈そのものです）。

そのうえで、同じ差分の中に「修正」と「再構築」が両方入っています。順序を切り分けて読むと理解しやすいので、このレビューでも分けて扱います。

- 修正（挙動を変えた部分）: `RecorderActor::handle` の `Add` が「追加に成功した番組だけ」を返す（`state.rs:175–189`）
- 再構築（形を変えた部分）: `ReserveProgramUseCase` が自前の actor を持つ（`live.rs:12–113`）、`exec` の引数を構築時移動（`command/recorder.rs:66–73`）

この再構築は現状では mutable な状態を何も所有していません。`ReserveProgramActorRef` のフィールドはすべて不変の依存（client / handle / path / buffer）です。これは本リポジトリ自身の付録 [B-3 §1](../appendix/design-notes-b3.md) の判断表にある「状態を持たない段を actor にすると『状態を持たない actor』= タスク + channel になる」にそのまま該当します。否定するものではありませんが、このリポジトリが既に文書化した判断軸とコードの間に隙ができたことが一番大きな論点です（観点4）。

ツールによる確認結果（実行したのは以下だけです。実行していない検証は各観点で明示しています）:

| コマンド | 結果 |
|---|---|
| `cargo fmt --all --check` | 終了コード 0（差分なし） |
| `cargo clippy --all-targets` | 終了コード 0、`warning` 行数 0 |
| `cargo test`（hermetic tier） | 31 passed / 0 failed / 21 ignored（`AGENTS.md` の基準値と一致） |
| `cargo test -- --include-ignored`（live tier） | 未実行（radiko の実 API と JP egress に依存するため） |
| `jiff-0.2.38` のソース参照 | `SignedDuration::as_secs()` は `i64`（負値を保持）、`Zoned: Ord` 実装あり |

結論: P0 / P1 はありません。機能停止やデータ破損を示す根拠のある指摘はゼロです。P2 が 7 件、P3 が 10 件、要確認（設計・意図の確認）が 1 件。
ただし P2 のうち 3 件は「直すと元の意図どおりの挙動に戻る」性質のもの（tracing span の喪失 / 到達不能なエラー分岐 / 順序決定の実装漏れ）で、残りは設計判断とそれを文書に残すことの論点です。
live tier を実行していないことは留保になります。変更された `live.rs` の経路は hermetic tier で 1 行も実行されないためです（観点6）。

## 2. 観点別のファイル

| ファイル | 観点 | 主要な指摘 |
|---|---|---|
| [01-correctness-behavior.md](01-correctness-behavior.md) | 意味・正しさ（挙動と仕様） | F1-1 録音失敗時の再試行が無くなった（要確認）, F1-2 時刻計算は安全（指摘なし）, F1-3 `exec` の成功範囲 |
| [02-concurrency-ownership.md](02-concurrency-ownership.md) | 並行処理・所有権・観測性 | F2-1 同一タスク内の oneshot 往復と到達不能分岐, F2-2 `in_current_span()` の喪失, F2-3 良好な判断（fan-in 廃止・直列化の場） |
| [03-api-contract.md](03-api-contract.md) | API 契約・公開スコープ | F3-1 戻り値の契約が doc に無い / `#[must_use]`, F3-2 未使用の `derive(Clone)`, F3-3 エラー原文の消去 |
| [04-design-boundaries.md](04-design-boundaries.md) | 設計境界（actor 是否需要・抽象化） | F4-1 状態を持たない actor, F4-2 二重構造, F4-3 単一バリアントの enum, F4-4 設定の構築時注入は妥当（維持） |
| [05-determinism-persistence.md](05-determinism-persistence.md) | 決定論性・永続化フォーマット | F5-1 sort のタイが未解決（実測再現あり）, F5-2 追加ゼロでも書き込む |
| [06-naming-docs-tests.md](06-naming-docs-tests.md) | 命名・ログ・docs・テスト・レビュー可能性 | F6-1 docs の参照陳腐化, F6-2 回帰テストの不在, F6-3 命名, F6-4 コミット件名 |
| [99-learning-points.md](99-learning-points.md) | 学習ポイント・演習・未確認事項 | 転用できる判断ルール 6 件, 演習 4 問（手がかりと判断基準付き）, 未実行の検証一覧 |

読み順の推奨: 01 → 02 → 05（挙動と決定論の話が本体）→ 04（設計判断）→ 03 / 06（契約と文書）→ 99。

## 3. 重要度サマリ

| ID | 重要度 | 確信度 | 場所 | 要点 | 根拠の種別 |
|---|---|---|---|---|---|
| F1-1 | 要確認（影響 P2 相当） | 挙動:高 / 意図:不明 | `live.rs:102` + `state.rs:177–189` | 失敗したライブ録音がライブ経路で二度と再試行されない | 挙動はコード確認 / 意図は作者確認 |
| F1-3 | P3 | 高 | `live.rs:38–46` + `command/recorder.rs:81–84` | `exec` の成功が表す範囲（予約登録まで）が読めない | 追加の技術的観点 |
| F2-2 | P2 | 高 | `live.rs:104–108` | `tokio::spawn` は span を継承しない。`.in_current_span()` が消え、OTel 相関が切れる | Rust/tracing の動作（ガイドに該当なし） |
| F2-1 | P2 | 高 | `live.rs:104–108, 178–182` | 同一タスク内の oneshot 往復。エラー分岐は到達不能な部品 | Rust の制御フロー（コード確認） |
| F4-1 | P2 | 高（事実）/ 結論は作者判断 | `live.rs:53–113` | 状態を所有しない actor が 2 つ目。自前の付録 B-3 と ADR 無しで矛盾 | プロジェクト自身の文書 + 資料 §3 |
| F5-1 | P2 | 高 | `state.rs:206–217` | 「開始日時でソート」はタイが未解決で、結果は依然プロセスごとに変わる | Rust の動作（`HashMap` 反復順）+ 独立スニペットで再現 |
| F6-1 | P2 | 高 | `docs/appendix/design-notes-b3.md:148` 他 | 削除したメソッド名を docs が指したまま（この repo は docs が anchor） | プロジェクト規約 |
| F6-2 | P2 | 高 | `live.rs` 全体 | 変更した経路に hermetic なテストが無い。修正の回帰テストは actor 層のみ | 実測（test 実行ログ） |
| F3-1 | P2 | 高 | `state.rs:103–106` | 「追加できたものだけを返す」公開契約が doc/comment 無し。戻り値を無視すると元の原因に戻る | 資料 §13 / §14.11 |
| F2-4 | P3 | 高 | `live.rs:84–92, 104` | detached spawn の JoinHandle を捨てるため、panic が tracing に残らない（変更前と同じ） | Rust の動作 |
| F2-5 | P3 | 高 | `live.rs:102–109` | 番組数ぶん spawn に上限が無い（付録 B-4 / Step 10 の未実施対象。変更前と同じ） | プロジェクト docs |
| F4-2 | P3 | 高 | `live.rs:53–63` | `Actor` + `ActorRef` の二重構造は 1 つの `Arc<Self>` で置き換え可能 | 追加の技術的観点（§6.1 は例外に該当＝Arc 自体は正当） |
| F4-3 | P3 | 高 | `live.rs:49–51, 94–96` | 単一バリアントの `enum` + 網羅 match。actor を残すなら ADR に予定を書く | 追加の技術的観点（§3 の判断軸は類推） |
| F3-2 | P3 | 高 | `live.rs:12` | 使われなくなった `#[derive(Clone)]` | 資料 §9.1（アプリでは必要になってから） |
| F3-3 | P3 | 中 | `state.rs:108–118` | 同一失敗の二重処理 + 原文を消した `anyhow!` 生成 | 資料 §7.6 + 本 repo の `with_context` 使用実務 |
| F5-2 | P3 | 高（事実）/ 影響は未測 | `state.rs:187` | 追加 0 件でも毎回フル書き込み | 追加の技術的観点 |
| F6-3 | P3 | 中 | `live.rs:115, 178` | `reserve` という名前が仕事（1 時間待機して録音）を示さない / 2 組の類似名 | 好み / house convention（§12.1 は別物） |
| F6-4 | P3 | 高 | `8627b86`, `e894b49` | `refactor: .` は AGENTS.md のコミット規約（日本語 + 用件）を満たさない | プロジェクト規約 |
| F2-3 / F4-4 / F6-5 | 維持すべき良い判断 | — | — | fan-in 共有チャネルの廃止 / 設定の構築時注入 / ログレベルの見直し | — |

## 4. 直す順序の候補

以下は候補で、最終的に選ぶのは作者です。

1. F1-1 の意図を決める（これが決まらないと F2-1・F6-2 の「正しいテスト」も書けない）
2. F5-1（総順序）と F2-2（span）はどちらも小さく、元どおりの意図（順序の確定 / トレース相関）を達成させる
3. F3-1（契約を doc と `#[must_use]` で固定）
4. F4-1/F4-2/F4-3 を一気に決める（actor を残すなら ADR-011 を書くか、actor を外すか。中間が最も読みづらい）
5. F6-1/F6-4（docs と履歴の手入れ）
