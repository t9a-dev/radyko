# 観点6: 命名・ログ・docs・テスト・レビュー可能性

> 一覧・総評・重要度サマリ: [README.md](README.md) | 各観点: [01 挙動](01-correctness-behavior.md), [02 並行](02-concurrency-ownership.md), [03 API](03-api-contract.md), [04 設計境界](04-design-boundaries.md), [05 決定論](05-determinism-persistence.md), [06 docs・テスト](06-naming-docs-tests.md), [学習ポイント](99-learning-points.md)

対象: `src/recording/live.rs` の命名、`docs/` との整合、`tests/`

この観点は「細かい指摘」に見えますが、このリポジトリでは中心の話です。`AGENTS.md` は `docs/` を「統合された学習成果物」と位置づけ、docs 側が「AGENTS.md の規約」を参照しています。コードだけ整えて docs を放置すると、次のレビューで同じ判断をやり直すことになります。

---

## F6-1 【P2 / 確信度: 高】 削除したメソッド名を docs が現在形のまま指しています

削除された 2 つの名前が docs に残っています。

| 位置 | 記述 | 状態 |
|---|---|---|
| `docs/appendix/design-notes-b3.md:148` | 「ライブ録音（spawn されたタスク） / `recording/live.rs` の `spawn_reserve` 内 / 予約した番組数ぶん」 | 該当メソッドは `8627b86` で削除済み |
| `docs/appendix/design-notes.md:109` | 「`ReserveProgramUseCase::spawn_recording_event_handler` が spawn したタスク（録音完了時に `delete_reserved_program`）」 | 同上（`recording_event_handler` に置き換わった） |
| `docs/appendix/design-notes-actor.md:61` | `add_reserve_programs(&self, Vec<Program>)` の種類を「書き込み（+ 永続化）」とする表 | 意味が「書き込み + 選別して返す」に変わった（観点3 F3-1） |

これらの appendix に「実測日」や「時点」の注記はありません（grep で確認。付録 B-4 には「実測日: 2026-10-12」の注記があるのに、B-3 の該当表にはありません）。つまり現在形の記述として読めます。

`AGENTS.md` の ANTI-PATTERNS には「`reviews/` は凍結スナップショットなので、現在のツリーと突き合わせてから使え」とあります。docs 側にはその免責注記はありません（docs は生きている参照です）。ここが問題になります。

### 扱い方の 2 案

2 つあって、どちらでも一貫していればよい、という前提で挙げます。

- (A) 現在形として直す: 名前を今のコードに合わせる（`reserve` / `recording_event_handler`、または F4-1 で (A) を選んだなら元の形）。B-3 §3.1 の表の「ライブ録音」行は、「spawn されたタスクぶん同時実行数が増える」という趣旨はそのままで残っているので、場所の記述だけ更新すれば十分です。
- (B) 記録として凍結する: 表に「この表は `49409ef` 時点の計測。`live.rs` のメソッド名は `8627b86` で変わりました」と 1 行入れる（付録 B-4 の「実測日」表記に揃える形）。

私が推すのは (A) + B-4 にならった時点注記です。この repo の docs は「変更前 → 変更後 → 検証 → チェックポイント → ADR」という手順で書かれているので、コードを変えた Step に対応する ADR / 記述の更新がセットになっています。今回の変更（2 つ目の actor、`Add` の応答化、書き出し順）には ADR がありません（`docs/decisions.md` は ADR-008 まで + 009/010 はコメントアウトされたテンプレ）。

同種のズレとして、`AGENTS.md` の CONVENTIONS は「状態: 書き込み競合する `RecorderState` は actor、読み込み主体の `AppState::config` は `RwLock` のまま（Step 8）」と、所有する状態ごとの方針を書いていますが、状態を持たない actor の話はありません。これは「AGENTS.md を更新する」側の判断なので、このレビューでは変更していません。更新するなら、F4-1 で (A) を選ぶなら AGENTS.md は変更不要（actor は 1 つのまま）という関係もあります。

---

## F6-2 【P2 / 確信度: 高（実行ログあり）】 変更した `live.rs` の経路は hermetic tier で 1 行も走りません

`cargo test`（hermetic）を実測した結果: 31 passed / 0 failed / 21 ignored。このうち、`live.rs` を通るテストは次の 1 本だけです。

```text
tests/recording_program_test.rs::now_on_air_recording_test ... ignored, 実際に録音処理を走らせる都合上数秒を要するため
```

`AGENTS.md` にも「Known flaky tests: `now_on_air_recording_test` (real 5s live recording)」とあります。つまり、この修正が主に対象とする経路は (1) 通常 CI（GitHub Actions）では一切走らず、(2) 走る環境（Forgejo + JP egress）では flaky です。

### 現在テストされているものと、されていないもの

| 押さえられている | 押さえられていない |
|---|---|
| `RecorderActor` が 2 回目の同じ `ProgramId` を登録しない（`state.rs:394–399`。ただし `collect_aired_program_ids` の件数経由の間接確認で、戻り値は assert されていない（`state.rs:395` で破棄）） | 録音タスクが 1 本しか立たないこと（= 実際のバグの消滅） |
| 既存の予約ファイルから起動時に復元できること（`state.rs:246` 以降） | 予約失敗時の挙動（F1-1 の契約） |
| — | actor の `handle` が壊れたときに何が起きるか |

この修正の回帰テストは実はまだ書かれていません。上の「押さえられている」列は actor 内部の別不変条件を調べているだけで、`live.rs` の fan-out 条件（`added_programs` をめぐる判断）を調べていません。

### テストの設計

「spawn 回数」を hermetic に確かめるには、seam が要ります。現実的な 2 案:

(A) `port::RadikoClient` の test double を 1 個作る（`src/port/radiko_client.rs` は async 10 + sync 1 のメソッドを持っています。実装コストはここです）

```rust
// 変更例（説明用）
#[derive(Default)]
struct CountingRadikoClient { live_calls: AtomicUsize }
// … 他メソッドは unimplemented!() でもよい（このテストがそれらを呼ばないことが確定できるなら）
async fn media_playlist_url_for_live(&self, _station_id: StationId) -> anyhow::Result<String> {
    self.live_calls.fetch_add(1, Ordering::SeqCst);
    Err(anyhow::anyhow!("no stream in this test")) // 録音は失敗するが、呼ばれた本数は数えられる
}
```

これで「同一 `ProgramId` を 2 回 `exec` に流しても、`media_playlist_url_for_live` は 1 回しか呼ばれない」が書けます。録音はわざと失敗させてよい（本数だけが欲しい）。

`AGENTS.md` の ANTI-PATTERNS に「No mocks exist for the two ports; adding one is fine, but don't assume test doubles are the house style」とあるので、方針としては許容です。見返りも大きいです。`new_radiko_client` は構築時に認証するため（`AGENTS.md` NOTES: every command and most tests hit network）、fake を 1 つ置けば `tests/` の ignored 6 本のうちいくつかの network 依存も外れます。

(B) seam を増やさない（`hls::StreamHandler` を呼ぶ箇所を 1 本の `async fn` に切り出す等）。ただし新しい抽象を増やすので、(A) のほうが「既存の port を使う」方向で小さいと私は考えます。

いずれを選ぶにせよ、F1-1 の設計決定（失敗時に再試行するか）が先です。契約が決まらないと、期待する spawn 回数が書けません。

---

## F6-3 【P3 / 根拠: 好み・house convention（§12.1 は該当しない）】 名前が示す範囲が狭い / 2 組の類似名

### (a) `reserve()` は「録音する」までをやっています

`live.rs:115–150` の `reserve` の中身は待機 → auth refresh → ディレクトリ作成 → 録音開始 → 結果送付です。名前は「予約」だけを示しています。変更前は `spawn_reserve` で、「spawn して任せる」という呼び出し側の意図が名前に乗っていました。

実害として、今後 `reserve` を「予約するだけ」と思って呼ぶ人が現れます。1 時間 sleep する関数だという事実が名前に乗っていません。候補: `wait_and_record`, `record_at_airtime`, `run_reserved_recording`。

同じ関数内で `program_id` を抜いてから `program` を move している（`live.rs:140–141`）のは正しい書き方（所有権移動後の借用を避けている）で、これは良い点です。

### (b) `recording_event_handler` は名詞句で、対になる処理が見えません

`live.rs:178` は実際には「イベントを処理する」作業です（`handle_recording_event` の形）。さらに、`reserve` と `recording_event_handler` は同一タスクの前後半なのに、名前からそのペアであることが読み取れません（F2-1 で統合すればこの問題も同時に消えます）。

根拠の区別を明示します。資料 §12.1「メソッドの命名」は `as_` / `to_` / `into_` とレシーバーの対応についての節で、これは §12.1 の違反ではありません。「メソッド名は動詞」というのは Rust 標準ライブラリ慣習・一般論です。好みの範囲として読んでください。

### (c) `ReserveProgram*` と `Recorder*` の 2 組が同じ feature 内にあります

`recording/` のなかに、

- `RecorderState` / `RecorderActor` / `RecorderCommand`（状態を所有する本物の actor）
- `ReserveProgramUseCase` / `ReserveProgramActor` / `ReserveProgramActorRef` / `ReserveCommand`（状態を持たない actor）

の 2 組があります。grep しても jump しても、どちらの actor なのか名前では判別できません。`ActorRef` という接尾辞は Akka 用語で、このコードベースの他のどこにもありません。

これは F4-1 と同じ論点の別面です。F4-1 で (A) を選ぶなら、この 3 つの名前は消えるので、改名より先に設計を決めるのが結果的にいちばん小さい変更です。

（付随: 私有の `struct ReserveProgramActor` に対する `pub fn new`（`live.rs:66`）。無害ですが、private 型に `pub` を付けるのは「公開契約の説明」を増やすだけなので、`fn new` で足りています。）

---

## F6-4 【P3 / 根拠: プロジェクト規約】 `refactor: .` の 2 件は、この repo の運用で履歴を失います

`AGENTS.md` CONVENTIONS:「commit messages: Japanese; conventional-commit prefixes」。`8627b86` と `e894b49` はプレフィックスを満たしますが、用件（`: .` の中身）が空です。

実害: このレビュー中に「`ReserveProgramActor` がいつ入ったか」を調べるのに `git log -L` が必要でした（通常は `git log --oneline src/recording/live.rs` の件名で分かります）。docs が「Step / ADR / チェックポイント」で履歴を構造化している repo では、コミット件名が ADR の索引として機能している面があります。`fix:` と `refactor:` を分けたこと自体（`3b10b29` と `8627b86`）は良い運用です。件名の中身を書けば十分です。

---

## F6-5 【維持すべき良い判断】

- `trace!` → `info!` / `debug!` の分離（`live.rs:123–124`）。予約した番組を `info` に、待機秒を `debug` に落とした判断は妥当です。重複予約の問題を追いかけるのに必要な情報（どの番組を予約したか）が、既定レベルのログに出るようになりました。`live.rs` のこの変更は、F6-2 のテストが十分ではない現状を考えると、運用観察の面で価値が大きいです。
- `tests/recording_program_test.rs` で `TempDir::new_in("./")` を `ReserveProgramUseCase::new` より前に移した（`tests/recording_program_test.rs:45–48`）。`output_root_dir` が構築時に固定されるので、この順序変更は必須の追随です。正しくやっています。
- `tests/timefree_test.rs:63` の `.await?` 追加は新しい戻り値型への機械的な追随で、問題ありません（ただし F3-1 の通り、`?` だけだと戻り値の契約は検証されません）。

（軽微な注記・変更範囲外: `now_on_air_recording_test` は `tokio::time::sleep(recording_duration_secs)` 後にファイルを assert する時間依存で、かつ `TempDir` がテスト終了時に消えるため、走行中の録音タスクと競合し得ます。`AGENTS.md` が flaky として記録済みの性質で、この差分で変わったものではありません。）
