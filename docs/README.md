# radyko を「Rust らしい構成」へリファクタリングする — 方針と手順（統合版）

本書は radyko（radiko 非公式の録音・検索 CLI）を題材に、動作する Rust の CLI を
「Rust プロジェクトらしい構成」へ自分の手でリファクタリングするための唯一の教材です。

以前は `handson/`・`rust-standard/`・`refactoring-guide/`・`rust-refactoring/`・`design-reading/` に
方針が分かれ、しかも「オニオンを強める」「オニオンを解体する」という逆方向が並立していました。
本書はその全部を 1 か所に統合し、まず方針を 1 つに決め、その方針に沿った一本道の手順を示します。

- 読むだけではなくあなた自身が `src/` を変更します（エージェントは代行しません）。
- 各 Step は「変更前 → 変更後 → 検証 → チェックポイント → ADR」で書きます。変更対象の処理は省略しませんが、
  全文のコード・実測・失敗談は付録に置く場合があります（同じ内容を二箇所に置かないため）。
- 一般論・背景・参照資料・対比（オニオン維持）は付録へ分けました。本文は方針と手順に集中します。

## 読み方（所要時間の目安）

| 目的 | 読む範囲 | 目安 |
|---|---|---|
| まず全体像と方針を知る | §1 と §3 | 15 分 |
| 実際に手を動かす | §2 → §4 の Step 0〜10（3-B / 6-B を含む） | 通しで 2 日〜。Step 単位なら「Step ごとの目安」 |
| 判断に迷ったとき | §3 と [付録 B](appendix/design-notes.md) | 都度 |
| 状態の排他（actor / ロック）で迷ったとき | [付録 B-2](appendix/design-notes-actor.md)（`RecorderState`）・ [付録 B-3](appendix/design-notes-b3.md)（`RadikoAuth` と、パイプライン段を actor にしない判断） | 都度 |
| 同時に飛ぶ I/O の本数で迷ったとき | [付録 B-4](appendix/design-notes-b4.md)（段の数字と予算は別物。入れ子は積算する） | 都度 |
| 一次ソースを確認する | [付録 A](appendix/references.md) | 都度 |
| Workspace 分割に手を動かす | [Step 6-B](#step-6-b-発展実際に-3-クレートへ切る学習用ハンズオン) | 半日〜 |

### このリポジトリでの進捗

本書は「リファクタ開始前（`c9a51ec`、2026-10 時点）」を出発点として書いています。現在のブランチでは
Step 0〜8 を実施済み、Step 9〜10 は未実施です。同じ作業を繰り返さないため、着手前に次を確認してください。

| Step | 状態 | 証拠（コミット / 現状） |
|---|---|---|
| 0 特性テスト | 済 | `c29c402`（id3 のテスト） |
| 1 依存方向 | 済 | `dd4e347`（時計）、`78ac6eb`（合成起点） |
| 2 可視性 | 済 | `bcabf11` |
| 3 / 3-B 機能分割・`foo.rs` 化 | 済 | `2d0c731` |
| 4 型（`StationId`） | 済 | `6a620f2` |
| 5 エラー処理・`Utils` 分割 | 済 | `a8e25d8`、`32e09cd` |
| 6 / 6-B Workspace | 判断のみ（分割しない）/ 6-B は未実施 | — |
| 7 検証と ADR | 未記録 | `decisions.md` はテンプレートのまま |
| 8 `RecorderState` の actor 化 | 済 | `4702534` |
| 9 `RadikoAuth` | 未実施 | `radiko/` に `RwLock` が残存 |
| 10 HTTP 予算 | 未実施 | `src/http.rs` が無い |

- 対象 toolchain: rustc / cargo 1.98.0、edition 2024。
- 基準値の実測日: §2 の出発点は 2026-10-07（`c9a51ec` 時点）。Step 9 / 付録 B-3 と、現在の
  `cargo test` = 31 passed / 0 failed / 21 ignored は 2026-10-12 に再確認。
- 行番号ではなくファイルパス＋型名・関数名で所在を示します。

---

## 1. 方針（結論）

radyko は次の構成を推奨方針とします。

> radyko は「機能ごとのモジュール（feature-first）」を基本とし、層（domain / application …）は
> 依存の向きを説明する語として使う。境界 trait は外部 I/O と中心ロジックの境目だけに置く。
> package / crate / workspace は「測って見合う境界」があるときだけ切る。状態の排他は、
> 書き込み競合する状態を「同時アクセスを測って」1 本に束ねる。束ねる形は状態の形から選ぶ
> （逐次的に変わるコレクションは actor、まるごと置き換わる不変値は `watch` + 単一フライト、
> 読み手多数で書き込みの無いものは `RwLock`）。
> ただし所有する状態を持たないデータの流れ（パイプラインの各段）は actor 化しない。

### 1.1 目指す構成

| 軸 | 目指す形 | このプロジェクトでの意味 |
|---|---|---|
| モジュールの切り方 | 何を表すか（機能）で切る | `recording` / `discovery` / `radiko` / `program` / `media` |
| 変更の単位 | 1 機能が 1 モジュールに閉じる | 録音を変えるとき `recording/` を見る |
| 抽象化の量 | 境界だけ trait 化 | `RadikoClient` / `ReservedProgramRepository` の 2 つで足りる |
| 公開 API | 最小限。`lib.rs` に集約 | 内部モジュールは `pub(crate)`、`radiko` は既に 1 関数だけ公開 |
| 状態の排他 | 同時アクセスを先に測って使い分ける | 書き込み競合する `RecorderState` は actor 化（Step 8）。`RadikoAuth` は actor を試して失敗し、`watch` + 単一フライトを選んだ（Step 9）。読み手多数の `config` は `RwLock`。所有する状態のないパイプライン段は `Stream` のまま（付録 B-3） |
| 外向き I/O | 同時に飛ぶ本数を 1 箇所の予算で束ねる | 段の `buffer_unordered` は「仕事数」であって I/O の本数ではない。入れ子は積算するので、リクエスト単位の予算（セマフォ）を `RADYKO_CONCURRENCY` 1 個で決める（Step 10 / 付録 B-4） |
| 分割の単位 | module →（必要なら）crate → workspace | 単一バイナリ・Docker 配布では module までが基本 |

### 1.2 目指さない構成

- レイヤ first を目的化しない。`application/` `domain/` という層の箱を増やすことは改善ではありません。
  層は「依存の向き」を確かめる語として残し、第一分類を機能にします。
- trait を乱造しない。「テストのため」「将来差し替えるかも」で trait を作りません。
- 将来要件のための分割をしない。使われていない crate・空の crate・汎用 `utils` を作りません。

### 1.3 判断の 3 原則

1. 変更理由で切る。一緒に変わるものを同じモジュールに、別々に変わるものを別に。
2. 境界は測る。「分けると何がコンパイラに強制されるか」を説明できないなら分けない。
3. 可視性は最小。`private` → `pub(crate)` → `pub` の順で「必要になってから」上げる。

### 1.4 オニオン維持という選択肢について

クリーン / オニオン構成を保ったまま整える方向も、それ自体は妥当です。採用しなかった理由と、
どんな条件なら再検討するかは [付録 C](appendix/alternatives.md) にまとめました。

---

## 2. 出発点（リファクタ開始時点のスナップショット）

この節の数値・モジュール木・依存は、リファクタ開始前（`c9a51ec`、2026-10 時点）の実測です。
現在のブランチは Step 0〜8 実施済みで値は変わっています（例: `cargo test` は 28 → 31 passed、
モジュールは feature-first、`application/` / `domain/` は消滅）。「どこから始めたか」を残すための記録です。
現在の基準値と進捗は「読み方 → このリポジトリでの進捗」と §6 を参照してください。

### 2.1 Cargo 構成（`cargo metadata --no-deps` 実測）

```console
workspace_members: ['path+file:///home/t9a/gitdata/radyko#0.1.3']
target radyko ['lib']  src/lib.rs
target radyko ['bin']  src/main.rs
target common, load_config_test, recording_program_test,
       resolve_programs_test, rule_command_test, timefree_test  ['test']
```

package は 1 つ、target は 8 つ（lib 1・bin 1・integration test 6）。workspace はまだありません。
`rust-toolchain.toml` と `.cargo/config.toml` は存在しません。`publish = false`、`rust-version`（MSRV）未設定。

### 2.2 ソース規模と検証の基準値（開始時点の実測）

| 項目 | 実測値 |
|---|---|
| `src/**/*.rs` | 5,361 行 |
| `tests/**/*.rs` | 332 行 |
| `cargo test`（`#[ignore]` 除外） | 28 passed / 0 failed / 21 ignored、doctest 0 |
| `cargo clippy --all-targets` | 警告 0 件 |
| `cargo fmt --all --check` | 差分なし |
| `#[ignore]` 指定 | src 15 + tests 6 = 21 箇所 |
| `.clone()` | 96 箇所 |

「clippy 警告 0・fmt クリーン」は出発点の事実です。以降の Step で警告が増えたら、それは自分の変更が原因です。

### 2.3 出発点のモジュール木

```text
src/
├── main.rs            # mimalloc + cli::run()（14 行の薄い shim）
├── lib.rs             # 全モジュールを pub mod 公開 + RADYKO_TZ_NAME / RADYKO_CONCURRENCY
├── cli.rs             # clap 定義 + サブコマンド分岐 + telemetry 初期化
├── constants.rs       # #[cfg(test)] のテスト定数のみ
├── telemetry.rs       # tracing / OTLP 初期化
├── command/           # {recorder,rule,search}.rs（CLI → ユースケースの結線）
├── application/       # config / credential / state / hls / utils /
│                      #   port(trait) / usecase / program_resolver / program_selector / search_programs
├── domain/            # program/（型・時刻・バッファ） / media/（byte_size/id3/verify/audio_segments）
│                      #   region / station / search / logo（radiko XML の写し）
├── infrastructure/    # file_reserved_program_repository（予約ファイルの永続化）
└── radiko/            # 外部 API アダプタ（api / dto / mapper / client）
```

### 2.4 出発点の依存の向き（実測した「逆依存」）

依存は本来「command → application → domain」の内向きです。現状、外向きの参照（逆依存・実装参照）が残っています。

| 参照元 | 参照先 | 場所（シンボルで特定） | 問題 |
|---|---|---|---|
| `domain` | `application::utils::Utils` | `src/domain/program/program.rs` の `to_live_on_air_duration`（既定時計） | ドメインが外部（時計）に依存 |
| `application` | `cli::{RecorderArgs, RuleArgs}` | `src/application/state.rs` の `AppState::build_from_*` | アプリが CLI 型に依存 |
| `application` | `radiko::new_radiko_client` | `src/application/state.rs` の `AppState::build_from_*` | アプリが具象アダプタを直接呼ぶ |
| `application` | `reqwest` | `src/application/hls.rs`、`src/application/usecase/*` | 外部 I/O がアプリ層に直結 |

> 4 行目の `application → reqwest` は本書では対象外です。§3.5 の判断（差し替える相手が説明できないなら
> trait にしない）に従い、`reqwest::Client` は具象のまま共有して使います。表に挙げたのは「外部 I/O がどこにあるか」を
> 可視化するためで、変更指示ではありません。

`radiko/` はすでに良い例です。`radiko/mod.rs` は `pub use client::new_radiko_client;` の 1 関数だけを公開し、
`api` / `dto` / `mapper` は非公開です（`api/mod.rs` は `pub(in crate::radiko)`）。この形を他のモジュールにも広げます。

### 2.5 維持する外部挙動（変更してはいけないもの）

- CLI のサブコマンド・引数名・終了コード・stdout / stderr。
- 設定ファイル `radyko.toml` の形式（`EXAMPLE_CONFIG` と insta スナップショットが守る）。
- 録音予約ファイルの行形式 `<station_id> <start> <end> <info>`。
- 録音ファイル名・出力ディレクトリの意味（`Program::output_filename()` / `output_dir()`）。
- `#[ignore = "radiko apiに依存"]` の理由文字列と発動条件（self-hosted Forgejo CI のみ）。

---

## 3. 判断の道具箱

Step を進める前に、判断に使う言葉をそろえます。深い話は [付録 B](appendix/design-notes.md) に置きます。

### 3.1 module / crate / package / workspace

| 単位 | 何か | このプロジェクトでの扱い |
|---|---|---|
| package | `Cargo.toml` を持つ配布の単位 | いま `radyko` の 1 つ |
| crate | コンパイルの単位。lib / bin / test はそれぞれ別 crate | `src/lib.rs` と `src/main.rs` は別 crate。`main.rs` からは `radyko::`（lib の公開 API）経由でのみ触れる |
| module | 1 crate 内部の名前空間と可視性の境界 | 第一分類は機能（`recording` など） |
| workspace | 複数 package をまとめて管理する単位 | 独立配布・依存分離が正当化されるときだけ |

- `pub(crate)` は「同じ package の別 crate（bin / integration test）」には及びません。
  integration test から見えるのは `pub` だけです。この事実が可視性の設計を左右します。
- ファイル配置と公開面は分離できます。`foo.rs`（Rust 2018 方式）に `mod` 宣言と `pub use` を置き、
  実体を兄弟 `foo/` に置きます。radyko は `foo.rs` 方式を採用します（`radiko.rs` + `radiko/` 等）。
  既存の `foo/mod.rs`（`mod.rs` 方式）は Step 3-B の手順で `foo.rs` へ統一します。
  `foo.rs` と兄弟 `foo/` は共存でき、親の `pub mod foo;` は `foo.rs` を解決するため変更不要です。

### 3.2 機能で切る（feature-first）

「どの層か」ではなく「何を表すか」で切ります。radyko の機能は 4 つです。

| 機能 | 含むもの | 現状の場所 |
|---|---|---|
| 録音 (recording) | 予約・ライブ録音・タイムフリー・HLS・状態・予約永続化 | `application/usecase`, `hls`, `state`, `infrastructure` |
| 探索 (discovery) | 番組検索・ルール解決・一覧出力 | `command/{rule,search}`, `search_programs`, `program_selector`, `program_resolver` |
| radiko 接続 | 認証・番組表・検索・配信 URL の外部 API | `radiko/` |
| 共通の型 | 番組・時刻・メディア処理 | `domain/program`, `domain/media` |

> この 4 つの機能に加えて、機能をまたぐ横断物があります。`config/`（設定・資格情報）、`port/`（境界 trait）、
> `utils.rs`（時刻・出力先の準備）です。機能表には現れませんが、Step 3 のツリーには置き場所があります。

### 3.3 依存方向

- 矢印は内向き（機能 → 共通の型）。中心ロジックは CLI や具象アダプタを知りません。
- 相互参照を `utils` / `common` / `shared` に逃がして解消しません。型の置き場所か、呼び出しの調整役で解きます。
- 副作用（時計・HTTP・ファイル）は境界の外へ。`await` を含む関数はドメインの仕事ではありません。

#### 依存方向を測る（§1.3 原則 2 の道具）

依存の向きは本数を数えるのではなく、コンパイラと可視性に確かめさせるのを基本にします。

- `cargo check --all-targets` が通ること（内向きの依存が壊れていない）。
- 公開面を最小にした状態で、外から見える必要のあるものだけが `pub` であること（Step 2）。
- 禁止したい参照は `grep` で直接検索し、0 件を確認すること。
  例: `grep -rn "crate::application\|crate::domain" src --include='*.rs'`（feature-first 化の後は 0 件）。

- 依存のエッジを数値化して追うことはしません。数えるより、`cargo` と可視性で強制する方が確実で、
  メンテナンスも要りません。
- Step 1 と Step 3 の前後で、上記の `grep` と `cargo check` の結果を比べます。

### 3.4 可視性・型・エラーの最小原則

- 可視性: 呼び出し側が必要とする最小に。`pub` を足してコンパイルエラーを消さない。
- 型: newtype は「入口で不正値を弾く」ときだけ。無条件に増やさない。
- エラー: 外部入力は `Result` で伝播。`unwrap` / `expect` / `panic!` は「起き得ない不変条件」にだけ、
  理由を書いて残す。握りつぶし（`let _ =`）をしない。

### 3.5 境界 trait（port）の置き場所

radyko の `RadikoClient` / `ReservedProgramRepository` は外部 I/O と中心ロジックの境目に置く trait です。
モジュール設計で最も迷いやすい「trait をどこに定義するか」の判断軸を示します。

1. trait は「使う側」に定義する（依存逆転）。中心ロジック（consumer）が `RadikoClient` を必要とし、
   アダプタ（`radiko/`）がそれを実装します。定義をアダプタ側に置くと、中心ロジックが具象実装に依存してしまいます。
2. 具象型・関数・クロージャで足りるなら trait を作らない。差し替える相手と、差し替えを必要とする利用側を
   説明できないなら、抽象化のコストだけが残ります。
3. テストのためだけに trait を作らない。radyko は `#[ignore]` と純粋ロジックの分離で、オフライン検証をすでにできる状態にあります。
   「モックしたいから」は trait 導入の理由になりません（詳細: [付録 A](appendix/references.md) §2）。
4. 境界は 2 つで足りる。外部 API と永続化だけを trait にし、それ以外は具象で扱います。

> radiko 自身のモジュール設計は、この方針の実例です。`radiko.rs`（Step 3-B 前は `radiko/mod.rs`）は
> `new_radiko_client` の 1 関数だけを公開し、`api` / `dto` / `mapper` は非公開にしています
> （[付録 B](appendix/design-notes.md) §2 も参照）。

### 3.6 「このコードはどこに置くか」の決定手順

モジュール設計で最も多い悩みは「新しい型・関数をどこに置くか」です。上から順に 4 つの問いに答え、最初に当てはまった場所に置きます。

1. どの機能に属するか（録音 / 探索 / radiko 接続）。1 つに決まるならその機能のモジュールへ。
2. 2 つ以上の機能が使うか。使うなら「横断の共有物」へ（番組の型は `program/`、メディア処理は `media/`、設定は `config/`）。
3. 変更理由は同じか。同じなら同じモジュールへ、別なら分ける（§3.2 の「1 機能が 1 モジュール」）。
4. 外へ見せる必要があるか。無ければ `pub(crate)` 以下に留める（§3.4）。

> 例: `StationId`（番組を特定する型）→ ①②から `program/`。`ByteSize`（録音の検証に使う値）→ ①②から `media/`。
> 「値オブジェクトだから専用モジュール」とはしません（理由: [付録 B](appendix/design-notes.md) §1）。

#### 練習（Step 3 に進む前に 3 問）

上の 4 問を、実際に置く場所を決めてから答えを見てください。

| 型・関数 | 置く場所 | 決め手 |
|---|---|---|
| `RecordingEvent`（録音の完了・失敗の通知） | `recording/` | ① 録音だけが使う |
| `EXAMPLE_CONFIG`（`radyko init` の出力） | `config/` | ① 設定の関心。② 表示側も読むが「設定の例」なので config |
| `SeekStartAt`（15 秒刻みの配信時刻） | `program/` | ② 録音と radiko 接続の両方が使う共有の時刻型 |

> 外れても問題ありません。外れた理由（どの問いで迷ったか）を `decisions.md` に書いておくのが、この練習の目的です。

---

## 4. ハンズオン（一本道）

各 Step は 変更前 → 変更後 → 検証 → チェックポイント → ADR の順で書きます。
1 つの Step を終えるごとにコミットし、`cargo test` の基準値を確認してから次へ進んでください。

#### Step ごとの目安

| Step | 内容 | 主な操作対象 | 目安 |
|---|---|---|---|
| 0 | 振る舞いの固定（テスト追加） | `domain/media/id3.rs` | 15 分 |
| 1 | 依存方向（時計の注入・合成起点の移動） | `program.rs` / `usecase/reserve_program.rs` / `state.rs` / `command/*` | 30 分 |
| 2 | 可視性の最小化 | `lib.rs` / `application/mod.rs` / `domain/mod.rs` / `cli.rs` | 30 分 |
| 3 | 機能でモジュールを切る（移動） | `src/` 全体 + `tests/` | 半日 |
| 3-B | 物理配置を `foo.rs` 方式へ統一（`mod.rs` → `foo.rs`） | `src/**/mod.rs` → 対応する `foo.rs` | 1 時間 |
| 4 | 型で不正状態を防ぐ | `program_id.rs` / `radiko/mapper/program_mapper.rs` | 30 分 |
| 5 | エラー処理と実装の形（5-A〜5-F） | `config.rs` / `utils.rs` / `radiko/api/auth.rs` / `infrastructure/...` | 1 時間 |
| 6 | Workspace の計測判断 | `Cargo.toml` / Dockerfile / CI | 45 分 |
| 6-B | 発展: 実際に 3 クレートへ切る（学習用ハンズオン） | `Cargo.toml` / `src/` 全体 / `tests/` / Dockerfile / CI | 半日〜 |
| 7 | 検証と ADR | `docs/decisions.md` | 15 分 |
| 8 | 状態の排他制御を対比する（`RecorderState` の Actor 化） | `recording/state.rs` / `recording/live.rs` / `recording/timefree.rs` | 1 時間 |
| 9 | アダプタ内の共有状態を測る（`RadikoAuth` を actor 化してみる → 形を選び直す） | `radiko/api/auth.rs` / `radiko/client.rs` / `radiko/api/stream.rs` | 1.5 時間 |
| 10 | 外向き HTTP の同時数を予算で束ねる | `http.rs`（新規） / `recording/hls.rs` / `radiko/api/*` / `recording/timefree.rs` | 1.5 時間 |

- Step 3 が最も重い（ファイル移動と import 修正が中心）。時間が無い日は Step 単位で分けて構いません。
- コード例の省略基準: 冒頭で約束したとおり、変更対象の処理は省略しません（`…` や「ここに実装」で済ませない）。
  全文のコード・実測・失敗談は付録に置きます（Step 8〜10 が該当）。長い周辺コードは「変更前と同一」と明記して
  省きます。変更前コードは執筆時点の実ソースの引用です。
- 各 Step の「予測」は変更前コードを読んでから答えてください。答えは直下の変更後にあります。
- 各 Step の「ADR に残すこと」は参考解答です。まず自分の言葉で書いてから読み、
  [decisions.md](decisions.md) に記録してください。

#### 用語（初出のものを先に）

| 語 | 本書での意味 |
|---|---|
| Characterization Test（特性テスト） | 「今の挙動」を固定するテスト。実装が正しいかは検証せず、変更しても壊れていないことを保証する（Step 0） |
| composition root（合成起点） | 設定・アダプタ・状態を組み立てて接続する場所。radyko では `command/`（Step 1-B） |
| port（境界 trait） | 外部 I/O と中心ロジックの境目に置く trait。使う側が定義する（§3.5） |
| shim（足場） | 移行中だけ旧パスを新パスへ再エクスポートする仮のモジュール。完了後に削除する（Step 3） |
| actor（アクター） | 状態を所有する 1 タスク（`RecorderActor`）と、それをコマンド channel（`mpsc`）で操作するハンドル（`RecorderState`）。状態への経路を 1 本に束ね、ロック不要で競合を防ぐ（Step 8） |
| 単一フライト（single-flight） | 同時に届いた同じ依頼を 1 回の処理に束ね、その結果を全依頼者に返す。`RadikoAuth` のように「結果が依頼元によらず等価」なときに安全（Step 9） |
| watch（値の共有） | `tokio::sync::watch`。最新値を全読み手に配信する。読み取りは `borrow().clone()` で、`await` をまたぐロックが不要になる（内部の同期ロックを一瞬掴むだけ）。コマンド（`mpsc`）・依頼と応答（`oneshot`）とは役割が違う（Step 9） |
| 予算（budget） | 外向き I/O の同時数の上限。セマフォで実装し、取得はリクエストの直前・解放はレスポンス本文の終わり（Step 10） |
| セマフォ | 予算を配る仕組み（`tokio::sync::Semaphore`）。段の `buffer_unordered` と違い、クライアントをまたいで全体を 1 箇所で束ねる（Step 10） |

#### 詰まったときの復帰

```sh
git status                 # どのファイルを触ったか確認
git diff src/application   # 変更内容を確認
git restore src/application/state.rs   # 1 ファイルだけ元に戻す
git stash                  # 作業一式を一旦退避（git stash pop で戻す）
```

- Step 3 は移動が多く、途中でコンパイルが通らない状態が長く続きます。Step ごとにコミットして戻れる点を残してください。
- `cargo check` のエラーは「まだ直していない import」を知らせているだけです。エラーを消すために `pub` を足さないでください（§1.2）。

### Step 0: 振る舞いを固定する（Characterization Test）

学習目標: 変更の前後で「壊れていない」ことを機械的に確認できる状態を作る。

現状: `verify_recorded_file`（`src/domain/media/verify.rs`）には成功 / 失敗の 2 テストがありますが、
`skip_id3_tag_bytes`（`src/domain/media/id3.rs`）には回帰テストがありません。ID3 剥離は録音の要なので、
変更時の安全装置を先に用意します。

予測: 先頭が `"ID3"` でない入力と、10 バイト未満の入力で、`skip_id3_tag_bytes` はそれぞれどう振る舞うべきか。

#### テストの有無（変更前 → 変更後）

```text
verify_recorded_file   [成功/失敗 の 2 テスト]              verify_recorded_file   [2 テスト]
skip_id3_tag_bytes     [テストなし]                  →      skip_id3_tag_bytes     [正常/非タグ/短すぎ 3 テスト]
```

#### 変更前

`src/domain/media/id3.rs`（現行の末尾）

```rust
pub fn skip_id3_tag_bytes(mut audio_segment: Bytes) -> anyhow::Result<Bytes> {
    let header_size = 10;
    let footer_size = 10;

    if audio_segment.len() < header_size {
        bail!("too short for ID3 header");
    }
    if &audio_segment[0..3] != b"ID3" {
        warn!("ID3 header not found");
        return Ok(audio_segment);
    }

    let _version_bytes = 3..5;
    let flags = &audio_segment[5];
    let size = (audio_segment[6] as u32) << 21
        | (audio_segment[7] as u32) << 14
        | (audio_segment[8] as u32) << 7
        | (audio_segment[9] as u32);
    let mut total_size = header_size + size as usize;
    // footerは固定で10バイト
    let has_footer = (flags & 0x10) != 0;
    if has_footer {
        total_size += footer_size;
    }

    audio_segment.advance(total_size);
    Ok(audio_segment)
}
// テストなし
```

#### 変更後

`src/domain/media/id3.rs`（末尾に追加）

```rust
pub fn skip_id3_tag_bytes(mut audio_segment: Bytes) -> anyhow::Result<Bytes> {
    let header_size = 10;
    let footer_size = 10;

    if audio_segment.len() < header_size {
        bail!("too short for ID3 header");
    }
    if &audio_segment[0..3] != b"ID3" {
        warn!("ID3 header not found");
        return Ok(audio_segment);
    }

    let _version_bytes = 3..5;
    let flags = &audio_segment[5];
    let size = (audio_segment[6] as u32) << 21
        | (audio_segment[7] as u32) << 14
        | (audio_segment[8] as u32) << 7
        | (audio_segment[9] as u32);
    let mut total_size = header_size + size as usize;
    // footerは固定で10バイト
    let has_footer = (flags & 0x10) != 0;
    if has_footer {
        total_size += footer_size;
    }

    audio_segment.advance(total_size);
    Ok(audio_segment)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::{BufMut, BytesMut};

    fn packed_audio(id3: &[u8], audio: &[u8]) -> Bytes {
        let mut buf = BytesMut::new();
        buf.put_slice(id3);
        buf.put_slice(audio);
        buf.freeze()
    }

    #[test]
    fn skip_id3_tag_bytes_strips_header_and_footer() {
        // ID3v2 ヘッダー: "ID3" + version(2) + flags(1) + syncsafe size(4) = 10 バイト
        let mut id3 = Vec::new();
        id3.extend_from_slice(b"ID3");
        id3.extend_from_slice(&[3, 0]); // version
        id3.push(0x10); // flags: footer あり
        id3.extend_from_slice(&[0, 0, 0, 4]); // syncsafe size = 4
        id3.extend_from_slice(&[0u8; 4]); // タグ本体
        id3.extend_from_slice(&[0u8; 10]); // footer（固定 10 バイト）

        let audio: &[u8] = b"audio-bytes";
        let out = skip_id3_tag_bytes(packed_audio(&id3, audio)).unwrap();

        assert_eq!(&out[..], audio);
    }

    #[test]
    fn skip_id3_tag_bytes_returns_as_is_when_no_header() {
        // ID3 ヘッダーではない 10 バイト以上のデータ（先頭は AAC の sync word 相当）
        let no_header: &[u8] = b"\xff\xf1audio-bytes";
        let out = skip_id3_tag_bytes(Bytes::from_static(no_header)).unwrap();

        assert_eq!(&out[..], no_header);
    }

    #[test]
    fn skip_id3_tag_bytes_errors_when_too_short() {
        assert!(skip_id3_tag_bytes(Bytes::from_static(b"ID3")).is_err());
    }
}
```

> この時点で `cargo test` は 31 passed（28 + 新規 3）になります。これを新しい基準値として記録します。

#### 検証

```sh
cargo test 2>&1 | tail -20
cargo clippy --all-targets 2>&1 | grep -c '^warning: '
cargo fmt --all --check
```

- 期待: 31 passed / 21 ignored、clippy 警告 0、fmt 差分なし。

#### チェックポイント

- [ ] `skip_id3_tag_bytes` の正常系・非タグ・短すぎ、の 3 テストがある
- [ ] `cargo test` の合格数が基準値（31）と一致する

#### ADR に残すこと

- Decision: ID3 剥離の回帰テストを先に追加した
- Alternatives: なし（安全装置のため）
- Reconsider when: ID3 の仕様（ヘッダー・footer）を扱うコードを変えるとき

---

### Step 1: 依存の向きを直す

学習目標: 内向きの依存を回復する。ドメインから外部（時計）を除き、合成起点（composition root）を
`command` 層へ集める。

この Step で維持する外部挙動: CLI の動作・出力・終了コード。

予測: 現在の依存のうち、外向きの参照（逆依存・実装依存）を 3 つ挙げられるか。それぞれ「なぜ外向きか」も言えるか。

#### 依存の向き（変更前 → 変更後）

```text
変更前
  command     → application → domain        （内向きは維持）
  domain      → application                 ← 逆依存（時計 Utils）
  application → cli                         ← 逆依存（RecorderArgs / RuleArgs）
  application → radiko                      ← 実装依存（new_radiko_client）
  radiko      → application::port           （アダプタが port を実装）

変更後
  command     → application → domain        （内向き）
  command     → cli / radiko                （合成は外側 command で行う）
  radiko      → application::port           （アダプタが port を実装）
  domain      → （外部なし）
  application → （cli / radiko への参照なし）
```

#### 1-A. ドメインから時計を取り除く（`domain → application`）

`Program::to_live_on_air_duration` が `Utils::now_in_tz_tokyo()` を既定値として呼んでいるため、
ドメインが application に依存しています。時計は副作用なので、時刻は呼び出し側から渡します。

##### 変更前

`src/domain/program/program.rs`

```rust
use crate::{
    application::utils::Utils,
    domain::program::{EndAt, ProgramId, StartAt, StationId},
};
```

```rust
pub fn to_live_on_air_duration(
    &self,
    now: Option<Zoned>,
    start_buffer: &StartBuffer,
) -> Duration {
    Duration::from_secs(
        self.program_id()
            .start_at()
            .clone()
            .date()
            // .saturating_sub(start_buffer.duration())
            .duration_since(&now.unwrap_or(Utils::now_in_tz_tokyo()))
            .as_secs()
            .try_into()
            .unwrap_or(0_u64)
            .saturating_sub(start_buffer.secs()),
    )
}
```

##### 変更後

`src/domain/program/program.rs`

```rust
use std::{path::PathBuf, time::Duration};

use jiff::{ToSpan, Zoned};
use sanitise_file_name::sanitise;

use crate::domain::program::{
    BufferSecs, EndAt, ProgramId, RadykoDateTime, RecordingDurationBuffers,
    StartAt, StationId, duration_buffer::StartBuffer,
};
// use crate::application::utils::Utils; は削除（ドメインは時計を持たない）
```

```rust
/// 番組開始までの待機時間。時刻は呼び出し側が渡す（ドメインは時計を持たない）。
pub fn to_live_on_air_duration(&self, now: &Zoned, start_buffer: &StartBuffer) -> Duration {
    Duration::from_secs(
        self.program_id()
            .start_at()
            .clone()
            .date()
            .duration_since(now)
            .as_secs()
            .try_into()
            .unwrap_or(0_u64)
            .saturating_sub(start_buffer.secs()),
    )
}
```

呼び出し側 `src/application/usecase/reserve_program.rs`（`spawn_reserve` の中）

```rust
// 変更前
let wait_for_on_air_secs = program
    .to_live_on_air_duration(None, &buffer.start_buffer())
    .as_secs();

// 変更後: 時計はアプリ層で読む
let now = Utils::now_in_tz_tokyo();
let wait_for_on_air_secs = program
    .to_live_on_air_duration(&now, &buffer.start_buffer())
    .as_secs();
```

`src/application/usecase/reserve_program.rs` では、`Utils` を使うため import を 1 行追加します。

```rust
// src/application/usecase/reserve_program.rs（import に追加）
use crate::application::{hls::StreamHandler, port::RadikoClient, state::RecorderState, types::RecordingEvent, utils::Utils};
```

`src/domain/program/program.rs` のテスト（`Some(now)` → `&now`）

```rust
// 変更前
let to_live_on_air_duration =
    program.to_live_on_air_duration(Some(now), &StartBuffer::new(Duration::from_secs(30)));

// 変更後
let to_live_on_air_duration =
    program.to_live_on_air_duration(&now, &StartBuffer::new(Duration::from_secs(30)));
```

確認: `grep -rn "application::" src/domain` が `AGENTS.md` 以外で 0 件になる。

#### 1-B. 合成起点を `command` へ移す（`application → cli` / `application → radiko`）

`AppState` が `cli::{RecorderArgs, RuleArgs}` と `radiko::new_radiko_client` を知っています。
「設定とアダプタを組み立てる」のは外側（`command`）の仕事なので、`build_from_*` を `command` へ移します。

##### 変更前

`src/application/state.rs`

```rust
use crate::{application::credential::RadikoCredential, domain::program::RecordingDurationBuffers};
use crate::{
    application::{
        config::RadykoConfig,
        port::{RadikoClient, ReservedProgramRepository},
        utils::Utils,
    },
    cli::{RecorderArgs, RuleArgs},
    domain::program::{Program, ProgramId, RadykoDateTime},
    radiko::new_radiko_client,
};
```

```rust
impl AppState {
    pub async fn new(
        config: RadykoConfig,
        radiko_client: Arc<dyn RadikoClient>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            config: Arc::new(RwLock::new(config)),
            radiko_client,
        })
    }

    pub async fn build_from_recorder_args(args: RecorderArgs) -> anyhow::Result<Self> {
        let radyko_config = RadykoConfig::parse_from_path(args.config.config_path)?;
        let radiko_credential = RadikoCredential::load_from_env_file();
        let radiko_client = new_radiko_client(radiko_credential).await?;
        Self::new(radyko_config, radiko_client).await
    }

    pub async fn build_from_rule_args(args: RuleArgs) -> anyhow::Result<Self> {
        let radyko_config = RadykoConfig::parse_from_path(args.config.config_path)?;
        let radiko_credential = RadikoCredential::load_from_env_file();
        let radiko_client = new_radiko_client(radiko_credential).await?;
        Self::new(radyko_config, radiko_client).await
    }
```

##### 変更後

`src/application/state.rs`

```rust
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, RwLock},
};

use jiff::Zoned;
use tracing::error;

use crate::{
    application::{
        config::RadykoConfig,
        port::{RadikoClient, ReservedProgramRepository},
        utils::Utils,
    },
    domain::program::{Program, ProgramId, RadykoDateTime, RecordingDurationBuffers},
};
```

```rust
impl AppState {
    pub async fn new(
        config: RadykoConfig,
        radiko_client: Arc<dyn RadikoClient>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            config: Arc::new(RwLock::new(config)),
            radiko_client,
        })
    }
    // build_from_recorder_args / build_from_rule_args は削除（command へ移す）
```

`src/command/recorder.rs`

```rust
use crate::{
    application::{
        config::RadykoConfig,
        credential::RadikoCredential,
        port::RadikoClient,
        program_resolver,
        state::{AppState, RecorderState},
        usecase::{
            download_timefree::DownloadTimeFreeUseCase, reserve_program::ReserveProgramUseCase,
        },
        utils::Utils,
    },
    cli::RecorderArgs,
    infrastructure::new_file_reserved_repository,
    radiko::new_radiko_client,
};

#[tracing::instrument(name = "cli_command_recorder" skip(args))]
pub async fn run(args: RecorderArgs) -> anyhow::Result<()> {
    let radyko_config = RadykoConfig::parse_from_path(args.config.config_path.clone())?;
    let radiko_credential = RadikoCredential::load_from_env_file();
    let radiko_client = new_radiko_client(radiko_credential).await?;
    let app_state = Arc::new(AppState::new(radyko_config, radiko_client).await?);
    Utils::is_writable_output_dir(&app_state.output_dir().to_string_lossy());

    let mut reserve_schedule_update_interval = tokio::time::interval(
        tokio::time::Duration::from_secs(app_state.schedule_update_interval_secs()),
    );
    // 最初のtick()は即座に完了する
    reserve_schedule_update_interval.tick().await;

    // 録音ファイル出力ディレクトリ直下に録音予約管理ファイルを配置することでコンテナ環境でも追加の設定無しに永続化できる
    let reserved_state_file_path = app_state.output_dir().join("reserved_programs");
    let recorder_state = Arc::new(RecorderState::new(new_file_reserved_repository(
        reserved_state_file_path,
    )));
    let http_client = reqwest::Client::new();
    loop {
        let http_client = http_client.clone();
        exec_reserve_programs(
            http_client.clone(),
            Arc::clone(&app_state.radiko_client()),
            Arc::clone(&app_state),
            Arc::clone(&recorder_state),
        )
        .await?;
        exec_download_timefree(
            http_client,
            Arc::clone(&app_state.radiko_client()),
            Arc::clone(&recorder_state),
            app_state.output_dir(),
        )
        .await?;

        reserve_schedule_update_interval.tick().await;
        if let Err(e) = app_state.reload_config(args.config.config_path.clone()) {
            error!("error reload config: {:#?}", e);
        }
    }
}
```

`src/command/rule.rs`

```rust
use crate::{
    application::{
        config::RadykoConfig, credential::RadikoCredential,
        program_resolver, state::AppState, utils::Utils,
    },
    cli::RuleArgs,
    command::write_programs_to_stdout,
    radiko::new_radiko_client,
};

#[tracing::instrument(name = "cli_command_rule")]
pub async fn run(args: RuleArgs) -> anyhow::Result<()> {
    let radyko_config = RadykoConfig::parse_from_path(args.config.config_path.clone())?;
    let radiko_credential = RadikoCredential::load_from_env_file();
    let radiko_client = new_radiko_client(radiko_credential).await?;
    let app_state = Arc::new(AppState::new(radyko_config, radiko_client).await?);
    Utils::is_writable_output_dir(&app_state.output_dir().to_string_lossy());

    let program_selectors = app_state
        .config()
        .read()
        .expect("app_state config RwLock poisoned")
        .collect_program_selectors()?;
    let programs =
        program_resolver::resolve_selectors(app_state.radiko_client(), program_selectors).await?;
    write_programs_to_stdout(&programs)?;

    Ok(())
}
```

#### 検証

```sh
grep -rn "application::" src/domain | grep -v AGENTS.md   # 0 件
grep -rn "cli::" src/application; grep -rn "radiko::" src/application  # どちらも 0 件
cargo test
cargo clippy --all-targets
cargo fmt --all --check
```

- 期待: 31 passed / 21 ignored。外部挙動は不変。

#### 依存の向きの確認（Step 1 の前後）

- 変更前は、次の外向きの参照がありました。
  - `domain` → `application::utils::Utils`（時計）
  - `application` → `cli::{RecorderArgs, RuleArgs}`
  - `application` → `radiko::new_radiko_client`
- Step 1 後は検証コマンドの `grep` で上の 3 つが 0 件になります。
  `radiko` → `application::port` は残って構いません（アダプタが port を実装する正しい向きです）。

#### チェックポイント

- [ ] ドメインが application を参照していない
- [ ] `application/state.rs` が `cli` / `radiko` を参照していない
- [ ] 録音・rule コマンドの動作が変わっていない（reviewed: 出力・終了コード）
- [ ] 「時計はどこで読むか」を自分の言葉で説明できる

#### ADR に残すこと

- Decision: 時計はアプリ層で読み、ドメインには `&Zoned` を渡す。合成は `command` で行う
- Alternatives: ドメインに `domain::time` を置く案（副作用が内側に残るため不採用）、`Clock` trait を注入する案（この規模では過剰）
- Consequences: `AppState` が純粋なホルダーになる。`command` の責務が増える
- Reconsider when: アダプタの生成が複数コマンドで複雑化したとき（DI コンテナ / factory の導入を検討）

---

### Step 2: 公開 API を決める（可視性の最小化）

学習目標: `lib.rs` に公開面を集め、内部モジュールを外から見えなくする。
`radiko/` の「1 関数だけ公開」を他のモジュールへ広げる。

この Step で維持する外部挙動: integration test から見える公開 API。

予測: `application` と `domain` の各モジュールのうち、外（bin / integration test）から見えなくても困らないものはどれか。

#### 可視性（変更前 → 変更後）

```text
変更前: lib.rs が application / domain / command / radiko / infrastructure / telemetry をすべて pub mod。
        その内側もほぼ全部 pub。

変更後: 呼び出し側（bin / integration test）が名前で使うものだけ pub、内部は pub(crate)。
  application:  pub    = config / port / program_resolver / program_selector / state / types / usecase / utils
                pub(crate) = credential / hls / search_programs
  domain:       pub    = media / program
                pub(crate) = logo / region / station
                （domain::search は削除）
```

#### 2-A. 内部モジュールを `pub(crate)` にする

##### 変更前

`src/application/mod.rs`

```rust
pub mod config;
pub mod credential;
pub mod hls;
pub mod port;
pub mod program_resolver;
pub mod program_selector;
pub mod search_programs;
pub mod state;
pub mod types;
pub mod usecase;
pub mod utils;
```

`src/domain/mod.rs`

```rust
mod logo;
pub mod media;
pub mod program;
pub mod region;
pub mod search;
pub mod station;

pub use logo::*;
```

`src/cli.rs`

```rust
#[derive(Parser)]
#[command(
    name = "radyko(らでぃこ)",
    version,
    about = "非公式radikoクライアント（番組の録音・検索）"
)]
pub struct Cli {
    /// Log level: error, warn, info, debug, trace
    #[arg(short('l'), long, default_value = "info")]
    pub log_level: Option<String>,

    #[command(subcommand)]
    command: Option<Commands>,
}
```

##### 変更後

`src/application/mod.rs` は呼び出し側（bin / integration test）が名前で使うものだけ `pub` にし、
内部専用は `pub(crate)` にします。

```rust
pub mod config;
pub(crate) mod credential;      // crate 内でのみ使う（radiko の実装・合成）
pub(crate) mod hls;             // usecase からのみ使う
pub mod port;
pub mod program_resolver;
pub mod program_selector;       // config が返す型として公開面に現れる
pub(crate) mod search_programs; // command/search からのみ使う
pub mod state;
pub mod types;
pub mod usecase;
pub mod utils;                  // integration test が Utils を使う（tests/recording_program_test.rs）
```

`src/domain/mod.rs` は radiko の非公開 mapper からしか使わない XML 写し型を隠し、
死んでいる `search` を削除します。

```rust
pub mod media;
pub mod program;
pub(crate) mod logo;
pub(crate) mod region;
pub(crate) mod station;
// pub mod search は削除（domain::search::Filter は未使用。生きているのは radiko::api::search::Filter）
```

`logo` の glob 再エクスポート（`pub use logo::*;`）をやめるため、それに依存している import を直します。

`src/radiko/mapper/logo_mapper.rs`

```rust
// 変更前: domain 直下の再エクスポートに依存
use crate::{domain::Logo, radiko::dto::xml::logo_xml::LogoXml};

// 変更後: 実体のモジュールを指す
use crate::{domain::logo::Logo, radiko::dto::xml::logo_xml::LogoXml};
```

```sh
git rm src/domain/search.rs
```

`src/cli.rs` は `Cli` を `cli::run` からのみ使うので `pub(crate)` にします。

```rust
#[derive(Parser)]
#[command(name = "radyko(らでぃこ)", version, about = "非公式radikoクライアント（番組の録音・検索）")]
pub(crate) struct Cli {
    #[arg(short('l'), long, default_value = "info")]
    pub(crate) log_level: Option<String>,
    #[command(subcommand)]
    command: Option<Commands>,
}
```

> `RecorderArgs` / `RuleArgs` / `SearchArgs` / `ConfigArgs` は integration test が名前で使うので `pub` のまま
> （`tests/recording_program_test.rs` など）。integration test が内部を掴んでいる分だけ公開面が固定される、
> という事実を確認します。

#### 検証

```sh
cargo test            # integration test が公開 API でコンパイルできること
cargo clippy --all-targets
cargo fmt --all --check
```

- 期待: 31 passed / 21 ignored。`private_interfaces` 等の新規警告が出ないこと。

#### 狭めすぎた場合はこのエラーで分かる

`utils` を誤って `pub(crate)` にすると、integration test（別 crate）から見えなくなり、コンパイルで即分かります
（以下は標準的なメッセージの説明例。実際の文言はツールチェーンで確認してください）。

```console
error[E0603]: module import `utils` is private
  --> tests/recording_program_test.rs:9:13
   |
9  |             state::RecorderState, usecase::..., utils::Utils,
   |             ^^^^^ private module import
```

> 「外から見える必要が本当にあるか」を、コンパイラに確かめさせています。逆方向（`pub` を増やしてエラーを消す）は
> §1.2 の禁止事項です。

#### チェックポイント

- [ ] `credential` / `hls` / `search_programs` が `pub(crate)` になっている
- [ ] `domain` の XML 写し型が `pub(crate)`、`domain::search` が消えている
- [ ] `pub` を足してコンパイルエラーを解消していない（エラーの原因を可視性で直した）
- [ ] 「なぜ `program_selector` は `pub` のままか」を説明できる（`config` の返り値に現れるため）

#### ADR に残すこと

- Decision: 内部モジュールは `pub(crate)`。`lib.rs` と各 `mod.rs` に公開面を集める
- Alternatives: 全モジュールを `pub(crate)` にし `lib.rs` で `pub use`（integration test の import 書き換えが大きく、この Step では見送り）
- Consequences: 内部の移動が外に漏れにくくなる。integration test が古い経路に固定される
- Reconsider when: integration test を公開 API（`lib.rs` の `pub use`）経由に書き換えるとき

---

### Step 3: 機能でモジュールを切る（feature-first）

学習目標: 層（`application`/`domain`）の箱を第一分類から外し、機能（録音・探索・radiko・共通の型）で再配置する。
この Step は移動が中心で、コードの中身は変えません。`cargo check` のエラーを import の修正で消していきます。

予測: 「録音」を変えたいとき、いまの層 first 構成では何ファイルを見に行く必要があるか。機能で切った後はどうなるか。

> 答え: 現状は `application/usecase/*`（2）・`application/hls.rs`・`application/state.rs`・
> `infrastructure/...`・`domain/media/*`・`domain/program/duration_buffer.rs` と 6 か所以上をまたぎます。
> 機能で切れば `recording/` を開き、共有の型（`program/`・`media/`）は触りません。

> 順序について: Step 2 で `domain/mod.rs` を直した後に Step 3 で `domain/` が消えるのは無駄に見えますが、
> 「可視性を最小にする」判断は移動後にもそのまま効きます（`pub(crate)` の判断を先に練習しておく）。

#### 変更前（層 first）

```text
src/
├── cli.rs / lib.rs / main.rs / constants.rs / telemetry.rs
├── command/        recorder.rs   rule.rs   search.rs
├── application/    config.rs credential.rs state.rs hls.rs utils.rs
│                   port/ usecase/ program_resolver.rs program_selector.rs search_programs.rs
├── domain/         program/ media/ region.rs station.rs logo.rs
├── infrastructure/ file_reserved_program_repository.rs
└── radiko/         client.rs api/ dto/ mapper/
```

#### 変更後（feature-first）

```text
src/
├── cli.rs / lib.rs / main.rs / constants.rs / telemetry.rs
├── utils.rs                   # 旧 application/utils.rs（Utils 構造体ごと移動。分割は Step 5-F）
├── port.rs                    # 境界 trait（消費側）。公開面。実体は兄弟 port/
│   ├── radiko_client.rs       #   旧 application/port/radiko_client.rs
│   └── reserved_program_repository.rs
├── recording.rs               # 録音という機能。公開面（pub use で平坦化）。実体は兄弟 recording/
│   ├── live.rs                #   旧 application/usecase/reserve_program.rs
│   ├── timefree.rs            #   旧 application/usecase/download_timefree.rs
│   ├── hls.rs                 #   旧 application/hls.rs
│   ├── state.rs               #   旧 application/state.rs
│   ├── repository.rs          #   旧 infrastructure/file_reserved_program_repository.rs
│   └── event.rs               #   旧 application/types.rs の RecordingEvent
├── discovery.rs               # 探索・一覧という機能。実体は兄弟 discovery/
│   ├── resolver.rs            #   旧 application/program_resolver.rs
│   ├── selector.rs            #   旧 application/program_selector.rs
│   ├── search.rs              #   旧 application/search_programs.rs
│   └── types.rs               #   旧 application/types.rs の Keyword / Station
├── program.rs                 # 番組の型（旧 domain/program。duration_buffer.rs もここ）
│   ├── program.rs / program_id.rs / programs.rs / duration_buffer.rs / error.rs
├── media.rs                   # メディア処理（旧 domain/media）
│   ├── byte_size.rs / id3.rs / verify.rs / audio_segments.rs
├── config.rs                  # 設定・資格情報（旧 application/config.rs, credential.rs）
│   ├── config.rs / credential.rs
├── radiko.rs                  # 外部アダプタ。実体は兄弟 radiko/
│   ├── client.rs / api.rs / mapper.rs
│   └── dto.rs                 #   ワイヤ型 + 応答ミラー
│       └── region.rs / station.rs / logo.rs   # 旧 domain/{region,station,logo}.rs
│       └── json.rs / xml.rs
├── command.rs                 # CLI → 機能の結線（薄い。search.rs も残る）
└── telemetry.rs
```

> 上の「公開面 `foo.rs` + 実体 `foo/`」は、Step 3 の後に Step 3-B で `foo/mod.rs` から変換した形です。
> Step 3 の段階ではまだ `foo/mod.rs`（`mod.rs` 方式）のままでも構いません。変換の手順は Step 3-B を参照。

> `domain/region.rs`・`station.rs`・`logo.rs` は radiko 応答の写し（`Deserialize` を持つ DTO）で、使うのは
> `radiko/mapper` と `radiko/api/station.rs` だけです。radiko の境界に閉じるので `radiko/dto/` へ移します
> （付録 B §3「シリアライズは境界に置く」と一貫）。

> `duration_buffer.rs` は録音でも使いますが、`Program` が抱える共有の型なので `program/` に 1 か所だけ置きます
> （録音と番組の両方に置くと 1 ファイルが 2 か所になり、どちらが正になるか決まりません）。
> `program/` を `recording/` の中に入れないのは、探索と録音の両方が使う共有の型だからです。
> `application/types.rs` は `Keyword` / `Station`（探索）と `RecordingEvent`（録音）に分けます。
> `utils.rs` はこの Step では `Utils` 構造体ごと移動するだけで、自由関数への分割は Step 5-F で行います
> （「移動だけ」と「API の形を変える」を混ぜないため）。

`src/recording.rs`（公開面。実体は兄弟 `recording/` に置く。Step 3-B で変換する前は `src/recording/mod.rs` が同じ中身）

```rust
pub mod event;
pub mod hls;
pub mod live;
pub mod repository;
pub mod state;
pub mod timefree;

pub use live::ReserveProgramUseCase;
pub use state::RecorderState;
pub use timefree::DownloadTimeFreeUseCase;
```

`src/lib.rs`（モジュール宣言。変更前は `pub mod application/domain/...` の 8 個）

```rust
// 変更後
pub mod cli;
pub mod command;
pub mod config;
pub mod discovery;
pub mod media;
pub mod port;
pub mod program;
pub mod radiko;
pub mod recording;
pub mod telemetry;
pub mod utils;

mod constants;
```

`src/discovery.rs`

```rust
pub mod resolver;
pub mod search;
pub mod selector;
pub mod types;

pub use resolver::{resolve_program_ids, resolve_selectors, start_time_to_programs};
pub use search::search_programs;
pub use selector::ProgramSelector;
pub use types::{Keyword, Station};
```

`src/config.rs`

```rust
mod config;
mod credential;

pub use config::{
    EXAMPLE_CONFIG, RadykoConfig, RadykoConfigKeywords, RadykoConfigRules, RecordingConfig,
    RecordingDurationBufferConfig,
};
pub use credential::RadikoCredential;
```

`src/program.rs` / `src/media.rs` は、旧 `domain/program/mod.rs`・`domain/media/mod.rs` の中身を
`src/program.rs`・`src/media.rs` へ移せます（宣言しているサブモジュールは同じ）。

#### 移行中の足場（shim）でビルドを通し続ける

約 20 ファイルを一度に動かすと、import の修正が終わるまでビルドが通りません。旧パスを一時的に再エクスポート
する足場を置いて、移動ごとに緑に戻しながら進めます。

```rust
// src/domain/mod.rs（一時 shim。呼び出し側を新経路へ置き換え終わったら削除する）
pub use crate::media as media;
pub use crate::program as program;
```

```rust
// src/application/mod.rs（一時 shim）
pub use crate::config as config;
pub use crate::port as port;
pub use crate::discovery as discovery;
pub use crate::recording as recording;
pub use crate::utils as utils;
```

この間、`crate::domain::program::Program` も `crate::application::state::RecorderState` もそのまま通ります。
呼び出し側を新しい経路へ置き換え終わったら、shim と `domain/`・`application/`・`infrastructure/` を削除します。

> shim は足場であって設計ではありません。残すと「どちらが正か」が分からなくなるため、同じ Step 内で
> 必ず削除します（§1.2「将来要件のための分割をしない」）。

#### パス移動の対応表（import の置換に使う）

| 旧パス | 新パス |
|---|---|
| `crate::application::config` | `crate::config` |
| `crate::application::credential` | `crate::config::credential` |
| `crate::application::port` | `crate::port` |
| `crate::application::program_resolver` | `crate::discovery::resolver` |
| `crate::application::program_selector` | `crate::discovery::selector` |
| `crate::application::search_programs` | `crate::discovery::search` |
| `crate::application::state` | `crate::recording::state` |
| `crate::application::types::Keyword` / `Station` | `crate::discovery::types` |
| `crate::application::types::RecordingEvent` | `crate::recording::event` |
| `crate::application::usecase::reserve_program` | `crate::recording::live` |
| `crate::application::usecase::download_timefree` | `crate::recording::timefree` |
| `crate::application::hls` | `crate::recording::hls` |
| `crate::application::utils::Utils` | `crate::utils::Utils`（Step 3 は移動のみ。自由関数化は Step 5-F） |
| `crate::infrastructure::new_file_reserved_repository` | `crate::recording::repository::new_file_reserved_repository` |
| `crate::domain::program` | `crate::program` |
| `crate::domain::media` | `crate::media` |
| `crate::domain::region` / `station` / `logo` | `crate::radiko::dto::{region, station, logo}` |
| `crate::radiko::new_radiko_client` | 変更なし |
| `crate::cli` / `crate::command` | 変更なし |

#### 進め方（移動だけ。共有型から順に）

移動順は「参照されている側から先に」が原則です。逆順にすると、移動のたびに大量の import を直すはめになります。

| 手順 | 移動 | 完了条件 |
|---|---|---|
| 0 | 復旧点を作る `git switch -c refactor/feature-first` | `cargo test` が 31 passed |
| 1 | `domain/program/` → `program/`、`domain/media/` → `media/`（+ shim） | 31 passed |
| 2 | `application/port/` → `port/`、`application/{config,credential}` → `config/` | 31 passed |
| 3 | `application/{usecase, hls, state}` と `infrastructure/` → `recording/` | 31 passed |
| 4 | `application/{program_resolver, program_selector, search_programs, types}` → `discovery/` | 31 passed |
| 5 | `application/utils.rs` → `utils.rs` | 31 passed |
| 6 | 呼び出し側（`src/` 全体と `tests/` 6 ファイル）を新経路へ置換 | 31 passed |
| 7 | shim と `domain/`・`application/`・`infrastructure/` を削除 | 31 passed・`src/application` / `src/domain` が消える |

- 各手順の終わりで `cargo check --all-targets` → `cargo test` → コミット。赤のまま次へ進まない。
- import 修正は rust-analyzer の Rename / Auto Import を使います。ファイルの中身は変えません。
- `tests/` の import も同じ変更の一部です（`tests/common.rs`、`load_config_test.rs`、`recording_program_test.rs`、
  `resolve_programs_test.rs`、`rule_command_test.rs`、`timefree_test.rs`）。
- 構造を変えたら、`src/**/AGENTS.md`（現状は層 first を記述）も同じコミットで更新します。ドキュメントが実装から
  ずれると、次の自分が「どちらが正か」で迷います。

#### 検証

```sh
cargo check --all-targets
cargo test
cargo clippy --all-targets
cargo fmt --all --check
find src -maxdepth 1 -type d            # application / domain / infrastructure が消えていること
grep -rn "crate::application\|crate::domain" src --include='*.rs'   # 0 件
```

- `src/application` / `src/domain` という層のディレクトリが消え、第一分類が機能名になっていることを確認します
  （shim 削除後）。`grep` が 0 件なら、呼び出し側も新経路へ移っています。
- 依存の向きは `cargo check` と可視性で確かめます（数値化はしません）。

#### チェックポイント

- [ ] 第一分類が機能（`recording` / `discovery` / `radiko` / `program` / `media`）になっている
- [ ] `application` / `domain` という層のディレクトリが第一分類から消えている
- [ ] `domain` の XML 写し型（`region` / `station` / `logo`）が `radiko/dto/` に移っている
- [ ] 移したファイルがすべて親モジュールから `mod` 宣言されている
- [ ] 移動で振る舞いを変えていない（テスト数・スナップショットが不変）
- [ ] 「この機能を変えたいとき、どのディレクトリを見るか」が即答できる

#### ADR に残すこと

- Decision: 第一分類を機能にする。層は依存の向きを説明する語として残す
- Alternatives: 層 first を維持（`application`/`domain`）（変更理由が層をまたぐため不採用）
- Consequences: 機能単位で探しやすくなる。依存方向は別途 `grep` / ツールで確認する必要がある
- Reconsider when: 機能が 5 つ以上に増え、共通の型が肥大化したとき

---

### Step 3-B: 物理配置を `foo.rs` 方式へ統一する（`mod.rs` → `foo.rs`）

学習目標: 物理配置（module の所在）と公開面（`pub use`）を分離する。中身は一切変えず、配置だけを変える。
`mod.rs` 方式から Rust 2018 現在の標準である `foo.rs` 方式へ、1 機能ずつ機械的に移します。

この Step で維持する外部挙動: 全て（public API・呼び出し経路・テスト数）。シンボル経路が不変なので、
import を 1 行も直す必要がありません。

> Step 3 までで第一分類は機能（`recording` / `discovery` / `program` / `media` / `config` / `port` …）になりました。
> この各ディレクトリの公開面を担う `mod.rs` を、兄弟の `foo.rs` へ移します。ディレクトリ名・ファイル名・経路は変えません。
> 変えるのは「公開面を記述しているファイル」だけです。

##### 変換規則

| 変更前（`mod.rs` 方式） | 変更後（`foo.rs` 方式） |
|---|---|
| `src/port/mod.rs` | `src/port.rs` + 兄弟 `port/`（実体は移動しない） |
| `src/recording/mod.rs` | `src/recording.rs` + 兄弟 `recording/` |
| `src/discovery/mod.rs` | `src/discovery.rs` + 兄弟 `discovery/` |
| `src/program/mod.rs` | `src/program.rs` + 兄弟 `program/` |
| `src/media/mod.rs` | `src/media.rs` + 兄弟 `media/` |
| `src/config/mod.rs` | `src/config.rs` + 兄弟 `config/` |
| `src/command/mod.rs` | `src/command.rs` + 兄弟 `command/` |
| `src/port/radiko_client.rs` 等 | 移動しない（経路が `crate::port::radiko_client` のままのため） |

- `foo.rs` と兄弟 `foo/` は共存できます。親の `pub mod foo;`（`lib.rs` など）は、`foo.rs` があればそれを
  解決し、なければ `foo/mod.rs` を解決します。したがって親の `mod` 宣言は何も直す必要がありません。
- 中身が「`mod` 宣言と `pub use` だけ」なので、`git mv` でそのまま移動できます（追加・削除は不要）。
- 対応する実体ファイル（`foo/bar.rs`）は 1 バイトも変えません。経路が同じなので、`crate::foo::bar` という
  参照は全てそのまま通ります。

##### 変更前

`src/recording/mod.rs`

```rust
pub mod event;
pub mod hls;
pub mod live;
pub mod repository;
pub mod state;
pub mod timefree;

pub use live::ReserveProgramUseCase;
pub use state::RecorderState;
pub use timefree::DownloadTimeFreeUseCase;
```

##### 変更後

`src/recording.rs`（中身は変更前と同一。ファイルが 1 階層上に移るだけ）

```rust
pub mod event;
pub mod hls;
pub mod live;
pub mod repository;
pub mod state;
pub mod timefree;

pub use live::ReserveProgramUseCase;
pub use state::RecorderState;
pub use timefree::DownloadTimeFreeUseCase;
```

`src/recording/` 以下（`live.rs` など）は不変です。`src/recording/mod.rs` は削除します。

##### 進め方

1. 復旧点を作る `git switch -c refactor/foo-rs-layout`（Step 3 のコミットから分岐）。
2. 参照される側から順に 1 モジュールずつ変換します。
   - 例: `git mv src/recording/mod.rs src/recording.rs` → `cargo check --all-targets` → `cargo test` → コミット。
3. `cargo check` が緑のままなら、経路が正しく保たれている証拠です。赤が出たら「中身を変えた」ことが原因なので、
   戻して `git diff` で確認します（狭めるために `pub` を足したりはしない。§1.3 原則 3）。
4. ネストした `radiko/` 配下も同じ規則で変換します。
   `src/radiko/mod.rs` → `src/radiko.rs`、`src/radiko/api/mod.rs` → `src/radiko/api.rs`、
   `src/radiko/dto/mod.rs` → `src/radiko/dto.rs`、`src/radiko/mapper/mod.rs` → `src/radiko/mapper.rs`、
   `src/radiko/dto/json/mod.rs` → `src/radiko/dto/json.rs`、`src/radiko/dto/xml/mod.rs` → `src/radiko/dto/xml.rs`。
   内側（`api.rs` 等）から先に上げると、外側の `mod` 宣言の参照が先に揃い、`cargo check` が通りやすい順になります。
5. 全モジュールで `src/**/mod.rs` が 0 件になったら完了です。

> Step 3 の一時 shim（`src/domain/mod.rs` / `src/application/mod.rs`）は、Step 3 の「手順 7」で削除済みのはずです。
> まだ残っていたら、この Step 3-B を始める前に削除してから進めてください（shim は足場であり設計ではない）。

#### 検証

```sh
find src -name mod.rs           # 0 件なら完了
cargo check --all-targets       # 経路不変のため新規エラーが出ないこと
cargo test                      # 31 passed / 21 ignored を維持
cargo clippy --all-targets      # 警告 0
cargo fmt --all --check         # 差分なし
grep -rn "mod\.rs" src tests    # 残っているのはコメント・ドキュメントの言及のみ
```

- 期待: `find src -name mod.rs` が空、`cargo test` が Step 3 と同じ合格数。

#### チェックポイント

- [ ] `src/**/mod.rs` が 0 件（`find src -name mod.rs`）
- [ ] 対応する実体ファイル（`foo/bar.rs`）の中身を変えていない
- [ ] シンボル経路（`crate::recording::...` 等）が不変で、import を直していない
- [ ] 各モジュールで「公開面 `foo.rs` + 実体 `foo/`」の組が揃っている
- [ ] `pub` を足してコンパイルエラーを解消していない

#### ADR に残すこと

- Decision: 物理配置を `foo.rs`（Rust 2018 方式）に統一する。`mod.rs` は使わない
- Alternatives: `mod.rs` 方式を維持（現行 Rust でも動作するが、新規・標準の `foo.rs` 方式に合わせない理由がない）
- Consequences: 公開面（`pub use`）が名前空間の外側（`foo.rs`）に置かれ、物理配置の変更が公開面を壊しにくい。
  ファイル数・経路は実質変化なし
- Reconsider when: 大部分の module が再構成される大規模リファクタリングを行うとき（その機会に方式を再検討）
- 実際に手で触って分かったこと（`git mv` の順序・`cargo check` の振る舞い）も併記する

---

### Step 4: 型で不正状態を防ぐ

学習目標: newtype の入口で不変条件を守る。`StationId` は空文字を許しています。

この Step で維持する外部挙動: 予約ファイルの行形式・番組 ID の意味。

予測: `StationId::new("")` で何が起きるか。また `get()` は値を所有して返す必要があるか、借りれば済むか。

#### 不変条件（変更前 → 変更後）

```text
変更前: StationId::new("")    -> StationId("")     （空を許す）
        StationId::new("LFR") -> StationId("LFR")

変更後: StationId::new("")    -> Err("station_id must not be empty")
        StationId::new("LFR") -> Ok(StationId("LFR"))
        → 以降のコードは「空でない StationId」だけを受け取る
```

#### 変更前

`src/program/program_id.rs`

```rust
#[derive(Debug, Clone, Hash, PartialEq, Eq, Deserialize)]
pub struct StationId(String);

impl StationId {
    pub fn new(station_id: String) -> Self {
        Self(station_id)
    }

    pub fn get(self) -> String {
        self.0
    }
}
```

#### 変更後

`src/program/program_id.rs`

```rust
#[derive(Debug, Clone, Hash, PartialEq, Eq, Deserialize)]
pub struct StationId(String);

impl StationId {
    /// 空の放送局 ID は不正。ここで弾くことで、以降に不正値が流れない。
    pub fn new(station_id: String) -> anyhow::Result<Self> {
        if station_id.trim().is_empty() {
            anyhow::bail!("station_id must not be empty");
        }
        Ok(Self(station_id))
    }

    /// 借用で返す（呼び出し側が clone の要否を選べる）
    pub fn get(&self) -> &str {
        &self.0
    }
}
```

`Display` は `write!(f, "{}", self.0)` のまま変わりません。`StationId::new` は `anyhow::Result` を返すので、
radiko の mapper（戻り値のエラー型は `ProgramParseError`）では `map_err` で変換します。

`src/radiko/mapper/program_mapper.rs`（XML 版 `TryFrom<ProgramXml> for Program`）

```rust
// 変更後
Ok(Program::new(
    ProgramId::new(
        StationId::new(value.station_id)
            .map_err(|e| ProgramParseError::Invalid(format!("invalid station_id: {e:#?}")))?,
        StartAt::new(ft),
        EndAt::new(to),
    ),
    value.title.clone(),
    value.pfm.unwrap_or_default(),
))
```

同じファイルの JSON 版 `TryFrom<ProgramJson> for Program`（こちらも変更）

```rust
// 変更後
Ok(Program::new(
    ProgramId::new(
        StationId::new(value.station_id)
            .map_err(|e| ProgramParseError::Invalid(format!("invalid station_id: {e:#?}")))?,
        StartAt::new(ft),
        EndAt::new(to),
    ),
    value.title,
    value.performer,
))
```

> `?` をそのまま書くと `anyhow::Error` から `ProgramParseError` へ変換できずコンパイルエラー（E0277）に
> なります。mapper は「境界」なので、ここでドメインのエラー型へ詰め替えるのが正しい分担です。

> 補足（振り返り）: `ProgramId::parse_from_string`（`program_id.rs`）は同じモジュール内のため `StationId(...)` を
> 直接構築しており、空チェックを通りません。予約ファイルの形式は自分の出力なので「信頼してよい入力」と見なせますが、
> 検証入口を 1 か所にするなら `StationId::new` に寄せる余地があります。どちらを選ぶか、理由とともに考えてください。

テストの呼び出しが多くなるため、テスト用ヘルパーを用意して churn を抑えます。

`src/lib.rs` の `test_helper` に追加

```rust
pub fn station_id(id: &str) -> crate::domain::program::StationId {
    crate::domain::program::StationId::new(id.to_string()).expect("valid test station id")
}
```

`src/recording/state.rs` / `src/program/program.rs` のテスト

```rust
// 変更前
StationId::new("LFR".to_string())

// 変更後
crate::test_helper::station_id("LFR")
```

> 対象は `StationId::new` の呼び出し（`grep -rn "StationId::new" src tests`）。`test_helper` は
> `#[cfg(test)]` のクレート内モジュールなので、integration test（`tests/`）からは見えません。
> 今回 `StationId::new` を呼ぶのはクレート内のテストだけなので `test_helper::station_id` で足ります
> （integration test から必要になったら `tests/common.rs` に同じ helper を置きます）。

#### `get()` の呼び出し側（借用戻り値への追随）

`StationId::get` が `&str` を返すようになるため、`self` を消費していた呼び出しは clone が 1 つ減ります。

```rust
// 変更前（所有権を渡して中身を move）
program_id.station_id().clone().get()

// 変更後（借りるだけなので clone 不要）
program_id.station_id().get()
```

対象（シンボルで特定。行番号は追わない）:
- `src/radiko/api/endpoint.rs`: `Endpoint` の各 URL 組み立てで `program_id.station_id().clone().get()` としている式（タイムフリー配信 URL の組み立て）
- `src/radiko/api/program.rs`: `Program::weekly_programs_by_station` が使う `station_id.clone().get()`
- `src/radiko/client.rs`: `media_playlist_url_for_live` の `&station_id.get()`（余分な `&` を外す）
- `src/program/program.rs`: `Program::output_filename` 内の `format!` の `station_id().clone().get()`

`cargo check` が追随漏れを検出します。

#### 検証

```sh
cargo test
cargo clippy --all-targets
cargo fmt --all --check
```

- 追加テスト（任意）: 空文字で `StationId::new("".into())` が `Err` になること。

#### チェックポイント

- [ ] `StationId::new` が空を弾く
- [ ] 不正値は境界（mapper）で弾かれ、ドメイン内部に流れない
- [ ] `get` / `station_id` が `&str` / 借用になり、不要な clone が減った
- [ ] テストの churn を helper で抑えた理由を説明できる

#### ADR に残すこと

- Decision: `StationId` の入口で空を弾く。テストは helper で構築する
- Alternatives: 空を許して利用側で検証（不正値が全域に流れる）、無条件の newtype 増産（コスト過大）
- Consequences: 呼び出し側に `?` が増える。境界が 1 か所で守られる
- Reconsider when: 放送局 ID の形式（文字種・長さ）が仕様として固まったとき

---

### Step 5: エラー処理と実装の形を整える（握りつぶし・panic・空構造体）

学習目標: I/O エラーを握りつぶさず、外部入力で panic しない。panic してよいのは
「起き得ない不変条件」だけ、と線引きする。

予測: `let _ = reader.read_to_string(&mut buf)` が失敗したとき、利用者にはどんなエラーが見えるか。なぜ「TOML 構文エラー」に見えるのか。

#### エラーの扱い（変更前 → 変更後）

```text
読み取り: let _ = read_to_string(...)                 → .context("failed read config")?
出力先:   create_dir_all(...).unwrap_or_else(panic!)  → ensure_writable_output_dir(...)?
radiko:   headers().get(...).unwrap()                 → .context(...)?
予約作成: let _ = File::create_new(...)               → AlreadyExists 以外は Err
時計:     in_tz(RADYKO_TZ_NAME).unwrap()              → 理由付き expect（固定定数のみ残す）
```

#### 5-A. 設定読み込みの I/O エラーを伝播する

##### 変更前

`src/config/config.rs`

```rust
use std::{collections::HashMap, path::PathBuf, time::Duration};
// （他の import は変更前と同一）
pub fn parse<R: std::io::Read>(mut reader: R) -> anyhow::Result<Self> {
    let mut buf = String::new();
    let _ = reader.read_to_string(&mut buf);   // I/O エラーを捨てている

    Ok(toml::from_str::<Self>(&buf)?)
}
```

##### 変更後

`src/config/config.rs`

```rust
use anyhow::Context;
use std::{collections::HashMap, path::PathBuf, time::Duration};
// （他の import は変更前と同一）
pub fn parse<R: std::io::Read>(mut reader: R) -> anyhow::Result<Self> {
    let mut buf = String::new();
    reader
        .read_to_string(&mut buf)
        .context("failed read config")?;

    Ok(toml::from_str::<Self>(&buf)?)
}
```

> 読み取り失敗が「TOML 構文エラー」ではなく「読み取り失敗」として報告されるようになります（振る舞いが変わるバグ修正。
> リファクタリングではなく修正として分離し、ADR に残します）。

#### 5-B. 出力ディレクトリ検査の panic を `Result` にする

##### 変更前

`src/utils.rs`

```rust
/// 録音出力ディレクトリに書き込み可能かをチェック
pub fn is_writable_output_dir(output_dir: &str) {
    std::fs::create_dir_all(output_dir)
        .unwrap_or_else(|_| panic!("failed create directory: {:#?}", output_dir));
    tempfile::tempfile_in(output_dir).expect("failed create test_file in output_dir");
    info!("output_dir is writable");
}
```

##### 変更後

`src/utils.rs`

```rust
use anyhow::Context;
// （他の import は変更前と同一）
/// 録音出力ディレクトリが書き込み可能かを確認する。失敗は panic せず Err で返す。
pub fn ensure_writable_output_dir(output_dir: &str) -> anyhow::Result<()> {
    std::fs::create_dir_all(output_dir)
        .with_context(|| format!("failed create directory: {output_dir}"))?;
    tempfile::tempfile_in(output_dir)
        .with_context(|| format!("output_dir is not writable: {output_dir}"))?;
    info!("output_dir is writable");
    Ok(())
}
```

`src/command/recorder.rs` / `src/command/rule.rs`

```rust
// 変更前
Utils::is_writable_output_dir(&app_state.output_dir().to_string_lossy());

// 変更後
Utils::ensure_writable_output_dir(&app_state.output_dir().to_string_lossy())?;
```

`tests/recording_program_test.rs` も `Utils::now_in_tz_tokyo()` を使います。`Utils` のパスと形は Step 5-F で
変わるので、そこでまとめて追随します。

#### 5-C. radiko 応答ヘッダの `unwrap` をやめる

##### 変更前

`src/radiko/api/auth.rs`

```rust
use anyhow::{Result, anyhow, bail};
// （他の import は変更前と同一）
let auth_token = res_auth1.headers().get("X-Radiko-Authtoken").unwrap().to_str()?;
let offset = res_auth1.headers().get("X-Radiko-KeyOffset").unwrap().to_str()?.parse::<usize>()?;
let length = res_auth1.headers().get("X-Radiko-KeyLength").unwrap().to_str()?.parse::<usize>()?;
let partial_key = general_purpose::STANDARD.encode(&auth_key[offset..offset + length]);
```

##### 変更後

`src/radiko/api/auth.rs`

```rust
use anyhow::{Context, Result, anyhow, bail};
// （他の import は変更前と同一）
let auth_token = res_auth1
    .headers()
    .get("X-Radiko-Authtoken")
    .context("X-Radiko-Authtoken header not found")?
    .to_str()?;
let offset = res_auth1
    .headers()
    .get("X-Radiko-KeyOffset")
    .context("X-Radiko-KeyOffset header not found")?
    .to_str()?
    .parse::<usize>()?;
let length = res_auth1
    .headers()
    .get("X-Radiko-KeyLength")
    .context("X-Radiko-KeyLength header not found")?
    .to_str()?
    .parse::<usize>()?;
// 範囲外アクセスでも panic しないよう get() を使う
let key_range = offset..offset + length;
let key_slice = auth_key
    .get(key_range)
    .context("auth key range out of bounds")?;
let partial_key = general_purpose::STANDARD.encode(key_slice);
```

#### 5-D. 残してよい `unwrap` / `expect` の線引き

`Utils::now_in_tz_tokyo` の `unwrap` は外部入力ではなく、固定のタイムゾーン定数に由来します。
`RADYKO_TZ_NAME` はコード上の定数で常に有効なので、ここは「起き得ない不変条件」として `expect` に理由を書いて残せます。

```rust
pub fn now_in_tz_tokyo() -> Zoned {
    Zoned::now()
        .datetime()
        .in_tz(RADYKO_TZ_NAME)
        .expect("RADYKO_TZ_NAME is a valid compile-time constant")
}
```

判断基準: 外部入力・外部応答 → `Result`、コード定数・テストの前提 → 理由付き `expect`。

#### 5-E. 予約ファイル作成のエラーを伝播する

##### 変更前

`src/recording/repository.rs`

```rust
pub fn new_file_reserved_repository(
    reserved_state_file_path: PathBuf,
) -> Arc<dyn port::ReservedProgramRepository> {
    let _ = fs::File::create_new(reserved_state_file_path.as_path()); // 失敗を無視
    Arc::new(FileReservedProgramRepository {
        reserved_state_file_path,
    })
}
```

##### 変更後

`src/recording/repository.rs`

```rust
use anyhow::Context;
// （他の import は変更前と同一）
pub fn new_file_reserved_repository(
    reserved_state_file_path: PathBuf,
) -> anyhow::Result<Arc<dyn port::ReservedProgramRepository>> {
    match fs::File::create_new(reserved_state_file_path.as_path()) {
        // 既に存在するのは正常（前回までの予約ファイルを読む）
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => {
            return Err(e).with_context(|| {
                format!("failed create reserved_programs file: {reserved_state_file_path:?}")
            });
        }
    }

    Ok(Arc::new(FileReservedProgramRepository {
        reserved_state_file_path,
    }))
}
```

呼び出し側は `?` を付けます。

```rust
// src/command/recorder.rs
let recorder_state = Arc::new(RecorderState::new(new_file_reserved_repository(
    reserved_state_file_path,
)?));
```

> `tests/recording_program_test.rs`・`tests/timefree_test.rs` も同じ呼び出しをしているので `?` を付けます
> （テストは `anyhow::Result` を返しているのでそのまま書けます）。

#### 5-F. 空構造体 `Utils` を自由関数へ分ける

（5-A〜5-E はエラー処理、この 5-F だけは実装の形の整理です。Step 5 の見出しの後半がこれに当たります。）

Step 3 で `utils.rs` へ移した `Utils` は状態を持たない空構造体の名前空間です。Rust ではこの用途は
自由関数で表すのが自然で、`Utils::` を付ける理由がありません。あわせて「時刻」と「出力先」という
別の関心事に分けます（`utils` という曖昧な箱を残さない）。

##### 変更前

`src/utils.rs`

```rust
pub struct Utils {}

impl Utils {
    pub fn now_in_tz_tokyo() -> Zoned {
        Zoned::now()
            .datetime()
            .in_tz(RADYKO_TZ_NAME)
            .expect("RADYKO_TZ_NAME is a valid compile-time constant")
    }

    pub fn formated_now_in_tz_tokyo() -> anyhow::Result<String> {
        Ok(Self::now_in_tz_tokyo()
            .strftime("%Y-%m-%d %H:%M:%S")
            .to_string())
    }

    pub fn ensure_writable_output_dir(output_dir: &str) -> anyhow::Result<()> {
        std::fs::create_dir_all(output_dir)
            .with_context(|| format!("failed create directory: {output_dir}"))?;
        tempfile::tempfile_in(output_dir)
            .with_context(|| format!("output_dir is not writable: {output_dir}"))?;
        info!("output_dir is writable");
        Ok(())
    }
}
```

呼び出し側: `Utils::now_in_tz_tokyo()` / `Utils::ensure_writable_output_dir(...)`

##### 変更後

`src/time.rs`

```rust
use jiff::Zoned;
use crate::RADYKO_TZ_NAME;

pub fn now_in_tz_tokyo() -> Zoned {
    Zoned::now()
        .datetime()
        .in_tz(RADYKO_TZ_NAME)
        .expect("RADYKO_TZ_NAME is a valid compile-time constant")
}

pub fn formated_now_in_tz_tokyo() -> anyhow::Result<String> {
    Ok(now_in_tz_tokyo()
        .strftime("%Y-%m-%d %H:%M:%S")
        .to_string())
}
```

`src/recording/output.rs`

```rust
use anyhow::Context;
use tracing::info;

pub fn ensure_writable_output_dir(output_dir: &str) -> anyhow::Result<()> {
    std::fs::create_dir_all(output_dir)
        .with_context(|| format!("failed create directory: {output_dir}"))?;
    tempfile::tempfile_in(output_dir)
        .with_context(|| format!("output_dir is not writable: {output_dir}"))?;
    info!("output_dir is writable");
    Ok(())
}
```

呼び出し側（`Utils::` を外す）

```rust
// 変更前
let now = Utils::now_in_tz_tokyo();
Utils::ensure_writable_output_dir(&dir)?;

// 変更後
let now = now_in_tz_tokyo();
ensure_writable_output_dir(&dir)?;
```

対象（Step 3 後の経路で示す）:
- `now_in_tz_tokyo`: `src/recording/live.rs`、`src/recording/state.rs`、`src/discovery/selector.rs`、
  `src/radiko/client.rs`
- `ensure_writable_output_dir`: `src/command/recorder.rs`、`src/command/rule.rs`
- integration test: `tests/recording_program_test.rs`（`radyko::utils::Utils` →
  `radyko::time::now_in_tz_tokyo`）

> `formated_now_in_tz_tokyo` は呼び出し側がありません（未使用）。消すか残すかを判断し、残す場合は理由を
> ADR に書きます。ここでは「未使用である」と確認できれば十分です。

`mod` 宣言も更新します。

```rust
// src/lib.rs（追加・変更）
mod time;          // 旧 pub mod utils;

// src/recording.rs（追加）
pub mod output;
```

これで `src/utils.rs` は消え、`crate::utils` という経路も無くなります。

#### 意図的に残す `let _ =`（理由つき）

`grep -rn "let _ = " src` に残ってよいのは「失敗してもよい」と説明できるものだけです。

| 場所 | 残す理由 |
|---|---|
| `config/credential.rs` `let _ = dotenvy::from_path(...)` | `.env` は無くてもよい（環境変数から読める）。 |
| `radiko/client.rs` `let _ = condition.filter.insert(...)` | `Option` への insert は常に `Some` を返し、無視してよい。 |
| `recording/live.rs`・`recording/hls.rs` の `let _ = tx.send(...)` | 受信側が先に落ちていても、送信失敗は致命ではない。 |

`config/config.rs` と `recording/repository.rs` の `let _ =` は 5-A / 5-E で解消し、残しません。この基準を ADR に残します。

#### 検証

```sh
grep -rn "let _ = " src              # 意図した残りだけか確認
grep -rn "\.unwrap()\|panic!" src    # 外部入力由来が残っていないか
cargo test
cargo clippy --all-targets
cargo fmt --all --check
```

#### チェックポイント

- [ ] `let _ =` で I/O エラーを捨てていない（残るのは「理由つき」だけ）
- [ ] 出力ディレクトリの不備が panic ではなく `Err`（終了コード 1 は維持）
- [ ] 予約ファイル作成の失敗（既存以外）が `Err` で返る
- [ ] radiko 応答ヘッダ欠落・範囲外で panic しない
- [ ] 残した `expect` に理由がある
- [ ] 空構造体 `Utils` が消え、時刻（`time.rs`）と出力先（`recording/output.rs`）に分かれている
- [ ] 「リファクタリング」と「振る舞いを変えるバグ修正」を分けて説明できる

#### ADR に残すこと

- Decision: 外部 I/O・外部応答は `Result`。固定定数のみ理由付き `expect`
- Alternatives: `unwrap` を機械的に全廃（テストの前提が読みにくくなる）
- Consequences: 一部は振る舞いが変わる（エラー種別・panic → Err）。修正として分離
- Reconsider when: CI に `clippy -D warnings` を入れて panic 系 lint を強制するとき

---

### Step 6: Workspace を「測って」判断する

学習目標: package / crate / workspace を「分ける価値がある境界」で判断する。
まず、この規模で Workspace に分割したと仮定して何が起きるかを測り、それから決めます。

#### 6-A. 測ってから決める（実測の観点）

| 観点 | 問い | radyko の答え |
|---|---|---|
| 責務と API | 独立した役割と小さな公開 API があるか | `radiko` アダプタは独立。中心ロジックも切り出せる |
| 利用関係 | 複数の実行ファイル・再利用があるか | 単一バイナリのみ。再利用の予定なし |
| 依存関係 | 外部依存・features を分ける意味があるか | `radiko` だけ reqwest に依存。分離の意味はある |
| 制約 | package 間依存の方向を明示する価値があるか | module の `pub(crate)` でもある程度守れる |
| コスト | manifest・公開項目・テスト配置・移動の手間 | 増える。単一バイナリでは見合わない |

> 結論: この規模では single package + feature-first module を推奨（業務要件: 単一バイナリ・Docker 配布）。
> Workspace は「学習のための発展」または「独立配布・依存分離が実際に必要になったとき」に行います。

予測: 3 クレートに分けると、`cargo test` が実行するテストの範囲はどう変わるか。ルートの `tests/` はどうなるか。

#### 変更前（single package）/ 変更後（Workspace に分けた場合）

```text
変更前                                   変更後（発展）
radyko（package 1 つ）                    workspace（3 package）
├── src/lib.rs           ──────→         ├── crates/radyko/         # bin（cli / command / telemetry / main）
├── src/main.rs                          ├── crates/radyko-core/    # 中心ロジック
└── tests/                               └── crates/radyko-radiko/  # 外部アダプタ
```

#### 発展（分ける場合）: 3 クレートへ分ける

```text
Cargo.toml                     # [workspace] members = ["crates/*"]
crates/
├── radyko/                    # bin（cli / command / telemetry / main）
│   └── src/main.rs（ほか）
├── radyko-core/               # 中心ロジック（recording / discovery / program / media / config）
│   └── src/lib.rs
└── radyko-radiko/             # 外部アダプタ（radiko/）
    └── src/lib.rs
```

依存は一方向: `radyko (bin) → radyko-core ← radyko-radiko`。境界 trait（`RadikoClient`）は
`radyko-core` 側に置き、`radyko-radiko` が実装します。

ルート `Cargo.toml`（変更前）

```toml
[package]
name = "radyko"
# （他は現状のまま）
```

ルート `Cargo.toml`（変更後。virtual workspace）

```toml
[workspace]
members = ["crates/radyko", "crates/radyko-core", "crates/radyko-radiko"]
resolver = "3"                 # edition 2024 の package のみなら既定 "3"。明示して揺れを避ける

[workspace.package]
edition = "2024"
license = "MIT OR Apache-2.0"

[workspace.dependencies]
anyhow = "1.0.102"
tokio = { version = "1.52.3", features = ["full"] }
# （他の共有依存は省略）
```

`crates/radyko-core/Cargo.toml`

```toml
[package]
name = "radyko-core"
version = "0.1.3"
edition.workspace = true
license.workspace = true

[dependencies]
anyhow.workspace = true
tokio.workspace = true
# （他の依存は省略）
```

> 注意（rust-refactoring の実測に基づく）: virtual workspace では `cargo test` が member を横断しますが、
> ルートの `tests/` は自動で各 member のテストにはなりません。Dockerfile の `COPY` と
> `cargo build --release -p radyko`、CI の `cargo test --workspace` も合わせて直します。
> 「crate を増やせばビルドが速くなる」とは限りません。測ってから判断します。

> 上の概観は「判断のため」のものです。実際に手を動かして 3 クレートへ切る手順（予約・可視性の上げ直し・
> integration test の配置・Dockerfile / CI の直し方・`reqwest` が core に残るジレンマ）は、
> 次の Step 6-B に詳しく書いています。Step 6 だけ読んで「分けない」と決めた場合は、Step 6-B は読み飛ばして
> Step 7 へ進んで構いません。

#### 検証

```sh
cargo metadata --no-deps            # members / targets を確認
cargo build
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check
docker build .                       # Docker を使う場合
```

#### チェックポイント

- [ ] 分ける / 分けないを計測結果つきで説明できる
- [ ] 分けた場合、依存が一方向（core ← radiko）で循環がない
- [ ] テストの実行範囲が変わっていない（消えたテストがない）
- [ ] manifest の継承（`workspace = true`）を各所で明示している

#### ADR に残すこと

- Decision: この規模では single package + feature-first。Workspace は発展
- Alternatives: 直ちに 3 クレート化（manifest コスト増、テスト範囲の低下）
- Consequences: 配布が単純なまま。クレート境界を学ぶ機会は残る
- Reconsider when: 独立配布・別バイナリ・クレート毎の依存分離が必須になったとき

> Step 6 の結論は「workspace 化しない」。しかしクレート境界・公開 API・manifest 継承を自分の手で体感するために
> あえて切ってみたい場合は、次の Step 6-B へ進んでください。設計判断（切らない）と学習実践（切る）を
> 混ぜないために、この Step は Step 6-B と分離しています。

---

### Step 6-B: 発展・実際に 3 クレートへ切る（学習用ハンズオン）

学習目標: Step 6 で「切らない」と判断した上で、あえて 3 クレートへ分割し、crate 境界が
コンパイラに何を強制し、何を犠牲にするかを自分の手で確認する。
module の `pub(crate)` では守れない、crate 境界ならではの依存制御と公開 API 設計を体感します。

> 位置づけの注意: この Step の成果物（`crates/` 配下の workspace）は学習用の分岐です。
> Step 6 の設計判断（この規模では single package + feature-first が推奨）は変わらず、
> Step 6-B はその判断の「裏を取る」ための実践です。コミットは別ブランチ
> （例: `refactor/workspace-3crates`）に切り、検証が終わったら main へマージせず、
> このブランチをそのまま教材として残すか、破棄するかを選べます。

この Step で維持する外部挙動: CLI の動作・出力・終了コード・設定形式・予約ファイル形式・テスト数。

予測: 3 クレートへ分けたとき、今の `pub(crate)` で隠していた型はどうなるか。integration test はどうなるか。

> 答え: `pub(crate)` は「同じ crate の中で」だけ有効なので、crate をまたぐ型は `pub` に上げ直す必要があります。
> 「分割したのに公開 API が増えた」という一見逆説的な現象がここで起き、crate 境界のコストを実感できます。
> integration test（`tests/`）は lib crate の公開 API に依存しているため、テストの配置を決め直す必要があります。

#### 変更前（single package / feature-first、Step 3-B 完了時点の実ソース）

```text
Cargo.toml                     # [package] のみ。workspace なし
src/
├── lib.rs                     # 全モジュールを pub mod 公開
├── main.rs                    # mimalloc + cli::run()
├── cli.rs / command.rs / telemetry.rs / constants.rs
├── port.rs                    # 境界 trait（RadikoClient / ReservedProgramRepository）
├── recording.rs               # 録音
├── discovery.rs               # 探索
├── program.rs                 # 番組の型
├── media.rs                   # メディア処理
├── config.rs                  # 設定・資格情報
├── utils.rs                   # 時刻・出力先
└── radiko.rs                  # 外部 API アダプタ
tests/                         # integration test 6 本（common 含む）
```

#### 変更後（workspace 3 package）

```text
Cargo.toml                     # [workspace] members = ["crates/*"]
crates/
├── radyko/                    # bin（cli / command / telemetry / main）
│   ├── Cargo.toml
│   └── src/main.rs / cli.rs / command.rs / telemetry.rs
│                               # ↑ bin 専用（lib を持たせない場合）。integration test は
│                               #   lib crate にしかアクセスできない点に注意（後述の落とし穴）
├── radyko-core/               # 中心ロジック（port / recording / discovery / program / media / config / utils / constants）
│   ├── Cargo.toml
│   └── src/lib.rs（test_helper 含む）...
└── radyko-radiko/             # 外部アダプタ（radiko/ の中身）
    ├── Cargo.toml
    └── src/lib.rs ...
```

依存の向き（一方向・循環なし）:

```text
radyko (bin) ──→ radyko-core        # command が recording / discovery / config / port / utils を使う
radyko (bin) ──→ radyko-radiko      # command が new_radiko_client を呼ぶ（合成起点 = bin 側）
radyko-radiko ──→ radyko-core       # port（trait）・config::credential を参照
```

- 境界 trait（`RadikoClient` / `ReservedProgramRepository`）は radyko-core 側に置き、
  radyko-radiko が実装します（Step 3 で作った DIP がそのまま crate 境界を越えた形です）。
- `radyko (bin) → radyko-radiko` の依存は、command（合成起点）が `new_radiko_client` を直接呼ぶ
  ことから必須です（Step 1-B で「合成は outer の command で行う」と決めた判断の帰結）。
  もし「bin は radiko を知らない」形にしたいなら、合成起点を bin の外（例: factory）へ移す設計変更が
  必要になります。ここでも「crate 分割は、既存の合成起点の形をそのまま crate 境界に写すだけ」であることを実感できます。

#### 手順（参照される側から順に移動する。Step 3 と同じ原則）

| 手順 | 作業 | 完了条件 |
|---|---|---|
| 0 | 復旧点 `git switch -c refactor/workspace-3crates` | `cargo test` が現基準値（31 passed 相当） |
| 1 | ルート `Cargo.toml` を `[workspace]` に書き換え（下記） | `cargo metadata` で workspace 表示 |
| 2 | `crates/radyko-core` を作り、`port` / `program` / `media` / `recording` / `discovery` / `config` / `utils` / `constants` を移動 | `cargo check -p radyko-core` |
| 3 | `crates/radyko-radiko` を作り、`radiko/` の中身を移動（`RadikoClient` を実装） | `cargo check -p radyko-radiko` |
| 4 | `crates/radyko` を作り、`bin`（`cli` / `command` / `telemetry` / `main`）を移動 | `cargo check -p radyko` |
| 5 | `pub(crate)` → crate 境界をまたぐものは `pub` へ | `cargo check --workspace` |
| 6 | integration test を「どの crate のテストか」に応じて配置 | `cargo test --workspace` |
| 7 | Dockerfile / CI / bacon を workspace 対応 | `docker build .`（任意） |

##### 0. ルート Cargo.toml（virtual workspace 化）

変更前（現行）:

```toml
[package]
name = "radyko"
version = "0.1.3"
license = "MIT OR Apache-2.0"
edition = "2024"
publish = false
# （dependencies 多数）
```

変更後（virtual workspace。`[package]` が消える）:

```toml
[workspace]
members = ["crates/radyko", "crates/radyko-core", "crates/radyko-radiko"]
resolver = "3"                 # edition 2024 の package のみなら既定 "3"。明示して揺れを避ける

[workspace.package]
edition = "2024"
license = "MIT OR Apache-2.0"
version = "0.1.3"              # 全 member で揃える

[workspace.dependencies]
anyhow = "1.0.102"
tokio = { version = "1.52.3", features = ["full"] }
reqwest = { version = "0.12.28", default-features = false, features = ["cookies", "json", "charset", "http2", "hickory-dns", "rustls-tls"] }
# （他の共有依存は省略）
```

- `[workspace.dependencies]` に上げた依存は各 member で `xx.workspace = true` で参照します。
- features の分離を学ぶ: `reqwest` は「radiko 専用」と思いきや、`recording/hls.rs` でも使っている
  （後述の「学習の核心」を参照）。ここで「どの依存をどの crate に入れるか」を決めるのが、分割の設計判断です。
  実際に `reqwest` を使うファイルを `grep` して、crate ごとの依存を列挙し直してみてください。

##### 1. crates/radyko-core/Cargo.toml

```toml
[package]
name = "radyko-core"
version.workspace = true
edition.workspace = true
license.workspace = true
publish = false

[dependencies]
anyhow.workspace = true
tokio.workspace = true
jiff = "0.2.28"
reqwest = { workspace = true }        # 理由は下記の「学習の核心」参照
# （core が実際に使う依存だけを列挙する）
```

##### 2. crates/radyko-radiko/Cargo.toml

```toml
[package]
name = "radyko-radiko"
version.workspace = true
edition.workspace = true
license.workspace = true
publish = false

[dependencies]
radyko-core = { path = "../radyko-core" }   # port（trait）・config::credential を参照
anyhow.workspace = true
reqwest.workspace = true
# （radiko 固有の依存: base64 / hex / quick-xml / serde_json 等）
```

> ここが学習の核心（現実を観察する）: `grep -rn "reqwest" crates/radyko-core/src` を実行してください。
> `recording/hls.rs` や `recording/live.rs`・`recording/timefree.rs` が `reqwest::Client` を直接握っています。
> つまり「core が HTTP を知らない（reqwest に入らない）」という理想は、このソースでは既に破れています
> （§2.4 の「application → reqwest は本書では対象外」の判断と同じ現象が、crate 分割後もそのまま残る）。
>
> ここで学べるのは「crate 分割は魔法ではない」という事実です。分割しても、中心ロジック（recording）が
> HTTP クライアントを握ったままなら、`reqwest` は core の依存に残ります。crate 境界が意味を持つのは
> 「どこをアダプタ側に寄せるか」という設計判断を先に済ませた場合だけです。このジレンマを見つけたら、
> 次の 2 択を自分の言葉で考えてみてください（答案は ADR に）。
>
> - A: `hls.rs`（HLS ストリーム取得）を `radyko-radiko` 側へ寄せ、core から `reqwest` を消す。
>   依存の理想に近づくが、機能（録音）の一部が 2 つの crate にまたがる。
> - B: 現状のまま `reqwest` を core に入れる。分割コスト（manifest・可視性）だけが増え、
>   依存の強制という目的は実質得られない。
>
> どちらを選ぶにせよ、「分割だけでは依存は直らない」と実感できるのが、この Step の最大の収穫です。

##### 3. crates/radyko/Cargo.toml（bin）

```toml
[package]
name = "radyko"
version.workspace = true
edition.workspace = true
license.workspace = true
publish = false

[dependencies]
radyko-core = { path = "../radyko-core" }
radyko-radiko = { path = "../radyko-radiko" }   # command が new_radiko_client を呼ぶため必須
clap = { version = "4.6.1", features = ["derive"] }
mimalloc = { version = "0.1.48", features = ["v3"] }
# （cli / telemetry が使う依存を列挙）
```

##### 4. 可視性の上げ直し（`pub(crate)` → `pub`）

`pub(crate)` は crate 内限定です。`radyko-core` から `radyko-radiko`（または bin）へ型を渡すには
`pub` に上げる必要があります。典型的な箇所:

| 今の `pub(crate)` | 新たな公開の対象 | 備考 |
|---|---|---|
| `config::credential::RadikoCredential` | bin / radiko が使う | `radyko-core` の `pub` に |
| `port::RadikoClient` | `radyko-radiko` が実装する | 公開 trait |
| `program` / `media` の内部モジュール | radiko / recording 双方が使う | 公開 API に |

> ここで「分割で公開 API が増えた」と感じれば、それで正解です。module 内で `pub(crate)` にしておけた
> 型が、crate 境界を越えるために `pub` へ格上げされる。このコストが workspace 化の本質的な代償であり、
> Step 6 が「この規模では切らない」と結論した理由の裏付けになります。

> テスト用の共有定数も crate 境界を越えられない: `src/constants.rs`（`#[cfg(test)]` の
> `test_constants::TEST_STATION_ID`）と `src/lib.rs` 内の `test_helper`（`#[cfg(test)]`、`pub mod`）は、
> どちらも「クレート内テスト専用」です。crate を分けると `pub(crate)` の定数は他の crate から使えません。
> つまり `TEST_STATION_ID` を複数 crate のテストから使いたくなったら、テスト用クレート（`dev-dependencies` の
> 専用 crate）を作るか、定数を各 crate にコピーするかの選択が生じます。「テストのため」の共有物が、まず
> crate 境界の壁に当たることを実感してください。これも「分割の代償」の一つです。

##### 5. Integration test の配置

`tests/` は「lib の公開 API に対するテスト」です。3 クレートに分けたら、各テストがどの crate を
テストしているかを決めます:

- `radyko-core` をテストするもの → `crates/radyko-core/tests/`
- `radyko-radiko` をテストするもの → `crates/radyko-radiko/tests/`
- bin の CLI 挙動をテストするもの → `crates/radyko/tests/`

> 既存の `tests/` は「radyko lib の公開 API」に対するテスト: 現在の `tests/*.rs` は
> `use radyko::{recording::..., config::..., ...}` のように lib crate（`radyko`）の公開 API を直接参照しています。
> 分割後の構成では「`radyko` という lib は存在しません」（bin に lib を持たせる場合を除く）。つまりこの
> integration test をそのまま動かすには、参照先を `radyko-core` の公開 API に書き換える必要があります。
> 具体的には各テストの `use radyko::...` を `use radyko_core::...` に変え、テスト自体を
> `crates/radyko-core/tests/` へ移動します。これも「lib が無くなることの実感」です。

> bin 専用 crate の落とし穴: `crates/radyko` を lib を持たない bin 専用にすると、
> `crates/radyko/tests/` に置いた integration test は `use radyko::...` で lib 側を参照できません
> （integration test は lib crate の公開 API にしかアクセスできないため）。CLI の integration test を
> 置きたい場合は、bin crate に最小の lib（`src/lib.rs`）を持たせるか、`assert_cmd` 等でバイナリを
> 直接起動する方式に切り替えます。ここで「lib と bin の違い」を実感できます。

`cargo test`（ルート）は workspace 全体を実行します。`cargo test -p radyko-core` のように、
member を指定して一部だけ実行できることも確認してください。

##### 6. Dockerfile / CI / bacon

| ファイル | 変更点 |
|---|---|
| `Dockerfile` | `cargo build --release` のままではルートが bin package でなくなるため失敗する。`cargo build --release -p radyko` に直し、`COPY` も `crates/` を含める |
| `.github/workflows/ci.yml` | `cargo build` → `cargo build --workspace`、`cargo test` → `cargo test --workspace` |
| `.dockerignore` | `!Cargo.toml` に加えて `!crates/` を許可（現状の `!src/` は不要になる） |
| `bacon.toml` | `cargo build --all-targets` → `cargo build --workspace --all-targets`（任意） |

> これらは「手を動かして学ぶ」対象であり、実際に直すかは学習者の判断です。すぐ Docker ビルドまで
> 必要なければ、ローカルで `cargo build -p radyko && cargo run -- --help` を確認するだけでも構いません。

#### 検証

```sh
cargo metadata --no-deps            # members / targets の一覧
cargo check --workspace
cargo build -p radyko
cargo run -- --help                 # CLI が動くこと
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check
docker build .                       # Docker を使う場合（任意）
```

- 期待: テスト合格数が分割前と変わらない（消えたテストがない）。clippy 警告 0。fmt 差分なし。
- 分割後に新規 clippy 警告が出たら、それは公開対象が増えたため（例: `missing_docs` 系）のことが多い。
  警告の理由を読み、必要ならその場での対処（ドキュメント追記 or 警告の許容）を ADR に書いてください。
- `cargo test --workspace` が実行するテストの範囲が変わったこと（`tests/` が自動では member にならない）を確認する。

#### チェックポイント

- [ ] ルート `Cargo.toml` が virtual workspace になり、`[package]` が消えた
- [ ] `RadikoClient` trait が core 側にあり、`radyko-radiko` が実装している
- [ ] `grep -rn "reqwest" crates/radyko-core/src` で、どこに `reqwest` が残るか実際に観察した
- [ ] 「core が reqwest を握り続ける」という現実を踏まえ、A（hls を radiko 側へ）か B（reqwest を core に残す）を自分の言葉で選べる
- [ ] crate 境界をまたぐ型の公開面（`pub`）が、分割前と比べて何が増えたか列挙できる
- [ ] integration test がどの crate のテストか整理して配置した
- [ ] `cargo test --workspace` でテスト数が分割前と変わらない
- [ ] Dockerfile / CI のどこを直す必要があるか分かっている（直すかは任意）
- [ ] 「分割が便利なのはどこか」「分割の代償はどこか」を自分の言葉で言える

#### ADR に残すこと

- Decision: 学習目的で 3 クレートへ分割した（`radyko` / `radyko-core` / `radyko-radiko`）
- Alternatives: 分割しない（Step 6 の推奨。設計判断としてはこちらが本命）
- Consequences: crate 境界で依存が強制される。一方で公開 API が増えた（`pub(crate)` の格上げ）。manifest・テスト配置・Docker/CI のコストが増えた
- 観察: `recording/hls.rs` が `reqwest` を握ったままであり、分割後に「A（hls を radiko 側へ）か B（reqwest を core に残す）」の判断が残課題として浮き彫りになった。分割だけでは依存は直らない
- Reconsider when: 実際に `radyko-radiko` を独立配布・再利用するとき、または逆に「分割の代償が利点を上回る」と体感したとき（このブランチを破棄して Step 6 の判断へ戻る）

---

### Step 7: 検証と ADR

学習目標: 「確認した」証拠を残す。

- 各 Step の前後で基準値を比べます（合格数・警告数・fmt）。
- 実測した基準値と、`#[ignore]` により未検証の範囲（radiko Web API、Docker、OTel）を区別して記録します。
- 各 Step の ADR（Decision / Alternatives / Consequences / Reconsider when）を [decisions.md](decisions.md) に記録します。
  各 Step の「ADR に残すこと」は参考解答なので、先に自分の言葉で書いてから見比べてください。

#### 検証コマンド（リポジトリルート）

```sh
cargo fmt --all --check
cargo check --all-targets
cargo test
cargo clippy --all-targets
```

- `cargo test -- --include-ignored` は実行しない（radiko Web API に実アクセスし、国外 IP では失敗する）。
  live テストは self-hosted Forgejo CI 専用です。
- 変更後は手動で動作確認: `cargo run -- --help`、`cargo run -- init`、
  `cargo run -- search -k "オールナイトニッポン" -s "LFR"`（最後は live のため任意）。

#### 転移課題（ここまでの確認）

Step 0〜7 で学んだ判断が使えるかを確認します。Step 8・Step 9 はこの続き（状態の排他制御の対比）として読みます。

> 「録音済みファイルを、放送から 7 日後に自動削除する機能」を追加するとします。
> §3.6 の 4 問を使って、置く場所（モジュール・ファイル名）と公開面（`pub` か `pub(crate)` か）を決めてください。
> 決まったら `decisions.md` に ADR-007 として、不採用にした置き場所と理由も書きます。

判断の根拠が自分の言葉で書けていれば、本書の目的は達成されています。置き場所自体に唯一の正解はありません。

#### チェックポイント

- [ ] `cargo test` の合格数が自分の変更で減っていない
- [ ] clippy 警告 0・fmt 差分なし
- [ ] 実測値と未検証を区別して記録した
- [ ] 各 Step の ADR に `Reconsider when` がある
- [ ] 転移課題（ADR-007）を、不採用案つきで書けた

---

### Step 8: 状態の排他制御を対比する（`RecorderState` の Actor 化）

学習目標: 「ロック」と「actor」を、*なぜ*使い分けるかを判断できるようになる。
書き込みが競合する状態（`RecorderState`）は actor 化で競合を消し、読み手多数の状態
（`AppState::config`）は `RwLock` のまま、という併存を作る。付録 B §4 の判断軸
（「同時アクセスがあるかを先に測る」）を実際のコードで体感します。

> この Step は推奨の一本道の続き（Step 7 の後）です。Step 3 で feature-first 化した後の
> `recording/state.rs` を前提にします。内容の背景・詳しい対比は
> [付録 B-2](appendix/design-notes-actor.md) にあります。

この Step で維持する外部挙動: 予約の追加・削除・放送済み一覧・永続化ファイルの形式。

予測: 今、「録音完了」と「タイムフリー完了」は別のタスクから `RecorderState` を操作している
（Step 1 以降も同じ）。この「書き込み経路が 2 本」が `Arc<RwLock>` を「必要にしている」はずだ。
では、`AppState::config` はなぜ `RwLock` のままが良いのか。

> 答え: `config` はループごとに再読み込みがあり、読み手が多数です。書き込みが競合しないデータに
> actor を立てる利得は薄く、`RwLock` のままで自然です。この「書き込み経路を数える」判断が、付録 B §4 の
> 使いどころです。

#### 変更前（Step 3-B 後）

`src/recording/state.rs` の `RecorderState` は `Arc<RwLock<HashMap<ProgramId, String>>>` を抱えます。

```rust
struct RecorderStateRef {
    reserved_programs: Arc<RwLock<HashMap<ProgramId, String>>>,
    reserved_program_repository: Arc<dyn ReservedProgramRepository>,
}
```

- 公開操作は `add_reserve_programs` / `delete_reserved_program` / `collect_aired_program_ids` の 3 つで、
  うち書き込みが 2 つ。どちらも「削除 → 永続化」のように `read → modify → write` を 1 メソッドに含みます。
- 書き込み経路が 2 本（`recording/live.rs` の録音完了タスク / `recording/timefree.rs` のタイムフリー完了）に
  分かれているため、`RwLock` を外すと更新の取りこぼしが起きます。

#### 変更後（actor 化）

`RwLock` をやめ、コマンド channel（`mpsc`）+ 状態を所有する 1 タスクに置き換えます。

```rust
// src/recording/state.rs（要点）
pub enum RecorderCommand {
    Add(Vec<Program>),
    Delete(ProgramId),
    CollectAired(Option<Zoned>, oneshot::Sender<Vec<ProgramId>>),
}

#[derive(Clone)]
pub struct RecorderState {
    tx: mpsc::Sender<RecorderCommand>,   // ハンドルは Sender だけ
}

impl RecorderState {
    pub fn new(reserved_program_repository: Arc<dyn ReservedProgramRepository>) -> Self {
        let (tx, rx) = mpsc::channel(64);
        RecorderActor::new(reserved_program_repository).spawn(rx);
        Self { tx }
    }

    pub async fn add_reserve_programs(&self, programs: Vec<Program>) {
        if self.tx.send(RecorderCommand::Add(programs)).await.is_err() {
            error!("recorder actor has already been dropped");
        }
    }

    // delete_reserved_program も同形（fire-and-forget）。読み取りだけ oneshot で応答を待つ。
    pub async fn collect_aired_program_ids(
        &self,
        now: Option<Zoned>,
    ) -> anyhow::Result<Vec<ProgramId>> {
        let (reply, reply_rx) = oneshot::channel();
        self.tx
            .send(RecorderCommand::CollectAired(now, reply))
            .await
            .map_err(|_| anyhow::anyhow!("recorder actor has already been dropped"))?;
        Ok(reply_rx
            .await
            .map_err(|_| anyhow::anyhow!("recorder actor has been dropped while responding"))?)
    }
}

// アクター（RecorderActor）は HashMap を単独所有する。`handle` は同期関数で、
// 1 件のメッセージを最後まで処理するまで次を読まない。
struct RecorderActor {
    reserved_programs: HashMap<ProgramId, String>,   // ロック不要
    reserved_program_repository: Arc<dyn ReservedProgramRepository>,
}
```

- `handle` が `Delete` を「削除 → 永続化」まで一息で処理するため、`read → modify → write` の割込み
  （= 更新の取りこぼし）が原理的に起きません。`RwLock` なしで直列化できます。
- 読み取り（`CollectAired`）は `oneshot` で結果を返し、書き込み（`Add` / `Delete`）は fire-and-forget です。
- 出発点の `collect_aired_program_ids` は毎回ファイルを再読込していましたが、actor 化後は
  アクターが所有する in-memory の `reserved_programs` を参照します（常に最新。永続化形式は不変）。
- `RecorderActor` の全文・段階移行（shim）・テストの async 化は
  [付録 B-2 §4](appendix/design-notes-actor.md) にあります。

#### 呼び出し側（`.await` を足す）

`src/recording/live.rs` / `src/recording/timefree.rs`

```rust
// 変更前
self.recorder_state.add_reserve_programs(programs.clone());
// 変更後
self.recorder_state.add_reserve_programs(programs.clone()).await;

// 変更前
fn collect_aired_program_ids(&self, now: Option<Zoned>) -> anyhow::Result<Vec<ProgramId>> {
    self.recorder_state.collect_aired_program_ids(now)
}
// 変更後
async fn collect_aired_program_ids(&self, now: Option<Zoned>) -> anyhow::Result<Vec<ProgramId>> {
    self.recorder_state.collect_aired_program_ids(now).await
}
```

- 録音完了タスクの `delete_reserved_program(program_id)` も `.await` を付けます（タスクは async のため）。
- `command/recorder.rs` は `RecorderState::new(...)` を `Arc` で包んで渡すだけなので変更不要です
  （`Sender` 保持のハンドルは `Send + Sync` を満たします）。`AppState::config` は `RwLock` のまま変更しません。
- テスト（`state.rs` の `#[cfg(test)]` と `tests/*`）も `#[tokio::test]` 内で `.await` します。アクターは spawn
  されるため、テスト終了時に `RecorderState`（`tx`）が drop されれば `rx.recv()` が `None` を返して終了します。

#### 検証

```sh
cargo test 2>&1 | tail -20
cargo clippy --all-targets 2>&1 | grep -c '^warning: '
cargo fmt --all --check
grep -rn "RwLock<HashMap" src/recording/state.rs   # RecorderState 側から消えていること
```

- 期待: `#[ignore]` 以外は 31 passed / 21 ignored（Step 0 以降の基準値）、clippy 警告 0、fmt 差分なし。外部挙動は不変。
- `cargo test -- --include-ignored` は実行しません（radiko Web API に実アクセスし、国外 IP では失敗します。Step 7 と同様）。

#### チェックポイント

- [ ] `RecorderState` が `Sender` 保持の `Clone` ハンドルになり、`Arc<RwLock<HashMap<...>>>` が消えた
- [ ] 読み取り（`CollectAired`）は `oneshot`、書き込み（`Add` / `Delete`）は fire-and-forget、と分けた
- [ ] `AppState::config` は `RwLock` のまま（変更していない）
- [ ] 全呼び出し点で `.await` が付き、同期の shim が残っていない
- [ ] 「なぜ `config` は actor 化せず `RecorderState` は actor 化するか」を自分の言葉で説明できる

#### ADR に残すこと

- Decision: 書き込み競合する `RecorderState` は actor 化（`mpsc` + `oneshot`）し、読み手多数の
  `AppState::config` は `RwLock` のまま併存させる
- Alternatives: 両方を actor 化する（config は読み手多数のため利得薄）、全状態を `RwLock` に統一する（競合の取りこぼしをロックで防ぎ続ける）
- Consequences: RecorderState の API が async 化。競合の余地がなくなり `read → modify → write` の取りこぼしが起きない。config 側は従来どおり
- Reconsider when: config にも書き込み競合が生じたとき、または状態が巨大になり全体コピーが重くなったとき

---

### Step 9: アダプタ内の共有状態を測る（`RadikoAuth` の refresh を actor 化してみる）

学習目標: Step 8 の判断軸（「書き込み経路を数える」）を、機能モジュールの内部へ向け直す。
`RecorderState` と同じ形の競合が `radiko/` の中に残っていることを実測で確認し、
所有する状態がない場所（タイムフリー ダウンロードのパイプライン段）には同じ発想を当てはめない切り分けを学ぶ。
そして、軸が正しくても形は移らないことを測る。Step 8 の actor をそのまま持ち込むと失敗します（9-C）。
形は状態の形から選びます（9-D）。

> この Step は Step 8 の続きです。背景・段の棚卸し・失敗した形のコードは
> [付録 B-3](appendix/design-notes-b3.md) にあります。Step 8 を終えていることが前提です。
>
> 先に結論: `RadikoAuth` の競合は実在しましたが、actor は使いませんでした。
> まるごと置き換わる不変値なので、`watch`（値の配信）+ 世代番号による単一フライトが合いました。
> この Step は「試して、測って、選び直す」経過そのものが教材です。省略しないでください。

この Step で維持する外部挙動: `port::RadikoClient` のシグネチャ（`refresh_auth` を含む）。
`recording/` 側のコードと `command/` の結線。radiko 認証の仕様（auth1 → auth2 の手順）。
CLI の動作・終了コード。`#[ignore = "radiko apiに依存"]` の理由文字列。

予測: `recording/timefree.rs` のダウンロード処理を、ステップごとに独立した actor に置き換えられるか。
また `get_medialist_url_for_timefree` の中で `read()` は 3 回取られるが、その 1 個目はいつ解かれるか。

> 答え（要旨。実測と経緯は [付録 B-3](appendix/design-notes-b3.md) §1〜3）:
> - 段は actor にしません。段が扱うのは流れているデータで、所有すべき共有可変状態がないからです。
>   `Stream` + `buffer_unordered` が既に非同期パイプラインで、actor にするとバックプレッシャ・エラー伝播・
>   終了の合図を手で書き直すことになります。
> - 1 個目の guard は文の終わり（`;`）まで解かれません。`timefree_stream_url` の中と
>   `.send().await`（HTTP 1 往復）をまたぐため、tokio の `RwLock`（write-preferring + FIFO）では
>   `refresh_auth` の `write()` がその往復ぶん待ちます（実測: network 200ms → write 待ち 195ms）。
>   読み取りが書き込みを止めるのが本当の動機で、これは `RwLock` を強化しても直りません。
>
> 「同時に飛ぶ HTTP の本数」は別問題です（本編 Step 10 / [付録 B-4](appendix/design-notes-b4.md)）。

#### 変更前（`radiko/` の内部に残った read → modify → write）

`src/radiko/client.rs`

```rust
#[derive(Debug, Clone)]
struct RadikoClient {
    auth_state: Arc<RwLock<RadikoAuth>>,
    inner: Arc<RadikoClientRef>,
}
```

```rust
async fn refresh_auth(&self) -> anyhow::Result<()> {
    let refreshed_auth = self.auth_state.read().await.refresh_auth().await?;
    {
        let mut auth_state_guard = self.auth_state.write().await;
        *auth_state_guard = refreshed_auth;
    }

    Ok(())
}
```

`src/radiko/api/stream.rs`

```rust
#[derive(Debug)]
struct RadikoStreamRef {
    radiko_auth: Arc<RwLock<RadikoAuth>>,
}
```

```rust
async fn timefree_stream_url(&self, program_id: ProgramId, seek_start_at: SeekStartAt) -> String {
    let lsid = &self.inner.radiko_auth.read().await.lsid().to_string();
    if self.inner.radiko_auth.read().await.area_free() {
        Endpoint::timefree_for_area_free_playlist_create_url_endpoint(
            &program_id,
            &seek_start_at,
            lsid,
        )
    } else {
        Endpoint::timefree_playlist_create_url_endpoint(program_id, &seek_start_at, lsid)
    }
}
```

#### 9-A. 測る（書く前に数える）

| 問い | 実測 |
|---|---|
| 書き込み経路は幾本あるか | 2 本以上（`concurrent_timefree_downloads` の `buffer_unordered(2)` の内側 / `spawn_reserve` のタスクごと） |
| 1 回の refresh のコストは | `RadikoAuth::init` が 4 往復（資格情報ありで 6 往復） |
| refresh の結果は依頼元によって変わるか | 変わらない（`refresh_auth` は `&self` を使わず `credential` を読むだけ）。よって同時依頼を 1 回に束ねるのは安全 |
| 1 個目の guard はいつ解かれるか | 文の終わり（`;`）まで。`get_medialist_url_for_timefree` の 1 個目が `.send().await`（HTTP 1 往復）をまたぐ（実測: network 200ms → write 待ち 195ms） |

`grep` の実行例（Step の前後で比べる）:

```sh
grep -rn "radiko_auth\.read()" src/radiko     # 読み取り guard の数
grep -rn "RwLock" src/radiko                  # 9-D / 9-E の後で 0 件になること
```

> 詳細な実測（スタブ再現・入れ子 read の窓）は [付録 B-3 §3](appendix/design-notes-b3.md) にあります。
> 「結果が依頼元によらず等価」であることが、同時依頼を 1 回に束ねる（単一フライト）根拠です。
> `RecorderState` の `Delete` は状態に依存するので、この等価性はありませんでした。

#### 9-B. 最小修正: 1 操作 = 1 世代に揃える（actor なし）

先に、ロックを置き換えず世代の混在だけを直します。guard を 1 回取り、値を借りて引き回します。

```rust
// 変更後（stream.rs）
async fn timefree_stream_url(&self, program_id: ProgramId, seek_start_at: SeekStartAt) -> String {
    // 1 回の操作では 1 世代だけ使う（世代の混在を防ぐ）
    let auth = self.inner.radiko_auth.read().await;
    let lsid = auth.lsid().to_string();
    if auth.area_free() {
        ...
    }
}
```

`get_medialist_url_for_timefree`（同ファイル）も `http_client()` を取り直さず、同じ `auth` から取ります。

これで世代の混在と入れ子 read は消えますが、残るものが 2 つあります。
まず guard を 1 回に寄せても、その 1 個は network await をまたぎ続けるので、
「`write()` が HTTP 1 往復ぶん待つ」（9-A で実測した）は消えません。
そして 2 本の書き込み経路はそのままなので、`read → modify → write` の取りこぼしと重複認証も残っています。
この 9-B までが「ロックの使い方」の修正で、9-C 以降が「guard に値を置かない」設計へ変える修正です。
分けて体感してください。

#### 9-C. actor 化を試す（Step 8 と同じ形）

Step 8 とまったく同じ形（`mpsc` + `oneshot` + 1 タスク所有）から始めると、単一フライトのテストは失敗します。

```rust
// 試した形（抜粋）
async fn handle(&mut self, command: AuthCommand) {
    let AuthCommand::Refresh(reply) = command;
    self.waiters.push(reply);
    if self.in_flight { return; }               // 全員で待つ「はず」だった
    self.in_flight = true;
    let result = (self.authenticate)().await;   // ← ここで認証を待つ
    self.in_flight = false;
}
```

```console
assertion `left == right` failed
  left: 5    ← 認証が 5 回走った
 right: 1
```

理由: アクターは 1 件を最後まで処理するまで次を読まない。`handle` が認証を待つ間、他の依頼は
channel に残ったままで `waiters` に入らず、1 件ずつ処理されます。直列化（取りこぼしの解消）は達成されますが、
認証は束ならず、並列だった 5 回が逐列になって遅くなります。

「`handle` 内で await するのが悪いだけだ」という反論は正しいです（認証を task に逃がし `select!` で
2 系統待つ spawn 版は成立します）。ただし spawn 版は task・`select!`・寿命管理が増えるため、
同じ保証をより少ない部品で得られる `watch` + 世代番号を選びました。失敗の経過と spawn 版のコードは
[付録 B-3 §4.1〜4.1-bis](appendix/design-notes-b3.md) にあります。

> ここが Step 9 の中心です。判断軸（書き込み経路を数える）は正しかったのに、Step 8 の形をそのまま移すと
> 失敗しました。違いは状態の形です。`RecorderState` は逐次的に変わるコレクションなのでコマンド channel が合い、
> `RadikoAuth` はまるごと置き換わる不変値なので値の配信が合います。

#### 9-D. 形を選び直す: `watch`（値の配信）+ 単一フライト（世代番号）

要求を 3 つに分けて、それぞれに合う道具を選びます。

| 要求 | 道具 | 選ばないもの |
|---|---|---|
| 読み取りを「現在の 1 世代」で一貫させる | `watch::Receiver::borrow().clone()`（同期。`await` をまたぐロックがない） | `RwLock`（guard を取り直すと世代が混ざる） |
| refresh を直列化する | `tokio::sync::Mutex<()>`（`await` をまたぐので tokio 側。付録 B §4 の「`std` / `tokio` の使い分け」） | `std::sync::Mutex`（guard をまたいで `await` できない） |
| 同時依頼を 1 回の認証に束ねる | 世代番号の比較（ロックを取る前と後で違えば何もしない） | naive actor + `waiters`（9-C で失敗）。spawn 版は成立するが部品が増える（9-C の反論確認） |

`mpsc` も `oneshot` も使いません。コマンドを送りたいのではなく、現在の値が欲しいだけです。
[付録 B-2 §6](appendix/design-notes-actor.md) が「配信 vs 一点送り vs 値の共有」で選べと書いた通り、
これは最初から値の共有の話でした。

`AuthState` は `radiko/api/auth.rs` の中に置くのが要点です
（`RadikoAuth::init` と `RadikoAuthRef` は `auth` モジュールの private なので、
別ファイルにするとテスト用の擬似コンストラクタを生産コードに足すはめになります）。

```rust
// src/radiko/api/auth.rs（追加。全文は付録 B-3 §4.3）
type Authenticate = Box<dyn Fn() -> BoxFuture<'static, Result<RadikoAuth>> + Send + Sync>;

#[derive(Clone)]
pub(in crate::radiko) struct AuthState {
    inner: Arc<AuthStateRef>,
}

struct AuthStateRef {
    sender: watch::Sender<RadikoAuth>,
    current: watch::Receiver<RadikoAuth>,
    refreshing: Mutex<()>,        // refresh だけを直列化（await をまたぐので tokio の Mutex）
    generation: AtomicUsize,      // 単一フライトの判定
    authenticate: Authenticate,   // 本番は RadikoAuth::init、テストは呼び出し回数を数える閉包
}

impl AuthState {
    /// 現在の 1 世代だけを返す（同期。`await` をまたぐロックはない）。
    pub(in crate::radiko) fn current(&self) -> RadikoAuth {
        self.inner.current.borrow().clone()
    }

    /// 認証の再取得。同時依頼は 1 回の認証に束ねる（単一フライト）。
    pub(in crate::radiko) async fn refresh(&self) -> anyhow::Result<()> {
        let requested = self.inner.generation.load(Ordering::SeqCst);
        let _guard = self.inner.refreshing.lock().await;
        if self.inner.generation.load(Ordering::SeqCst) != requested {
            return Ok(());   // 待っている間に他の誰かが認証済み
        }
        let auth = (self.inner.authenticate)().await?;
        self.inner.sender.send_replace(auth);
        self.inner.generation.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}
```

> `AuthState::new` / `with_authenticator`（`watch::channel` の生成）と、`Authenticate` が Debug でないための
> 手書き `impl fmt::Debug` は [付録 B-3 §4.3](appendix/design-notes-b3.md) を参照してください。

`AuthCommand` も `AuthActor` も現れません。この状態に actor は不要だった、というのが 9-C の測った結果です。
ただし 9-A で数えた競合は消えます。「状態に触れる経路を 1 本に束ねる」という Step 8 の目的は、
`watch` の送信側 1 個 + `Mutex` 1 個で達成されています。所有は `AuthState` の中に閉じています。

> `tokio::sync::Mutex<()>` は「何も守っていないように」見えますが、役割は明確です —— 認証の直列化です。
> `RwLock<RadikoAuth>` と違い、guard の中に値がありません。値の読み取りは `watch` が担当し、ロックを通りません。
> 「ロックを消す」ことが目的ではなく、guard に値を置かないことが目的です。

> 失敗したときの意味が変わらないことも確認してください。認証が失敗すると世代は進まないので、
> 待っていた他の依頼も各自やり直します。これは
> 「失敗したら予約に残しておき次回実行時に処理する」（`recording/timefree.rs` の `handle_download_result`）
> という今の意味と同じ挙動です。9-F の 2 本目のテストがこれを固定します。

#### 9-E. 呼び出し側を追随させる

`src/radiko/client.rs` は保持する型をハンドルに置き換えます。

```rust
// 変更前
struct RadikoClient {
    auth_state: Arc<RwLock<RadikoAuth>>,
    inner: Arc<RadikoClientRef>,
}

async fn refresh_auth(&self) -> anyhow::Result<()> {
    let refreshed_auth = self.auth_state.read().await.refresh_auth().await?;
    {
        let mut auth_state_guard = self.auth_state.write().await;
        *auth_state_guard = refreshed_auth;
    }
    Ok(())
}
```

```rust
// 変更後
struct RadikoClient {
    auth: AuthState,
    inner: Arc<RadikoClientRef>,
}

async fn refresh_auth(&self) -> anyhow::Result<()> {
    self.auth.refresh().await
}
```

`auth_token` と `now_on_air_programs`（`client.rs`）の `self.auth_state.read().await.x()` は
`self.auth.current().x()` になります。`RadikoClient::init` / `init_inner` / `build_inner` の
`Arc<RwLock<RadikoAuth>>` は `AuthState` に置き換わり、`RadikoStream::new` へ `auth.clone()` を渡します。

> `RadikoClient` は `#[derive(Debug, Clone)]` なので、`AuthState` にも `Debug` と `Clone` が必要です。
> `watch::Receiver<T>` の `Debug` は `T: Debug` が条件で、`RadikoAuth` は derive 済みなので derive で足ります。
> ただし `Authenticate`（`Box<dyn Fn>`）は Debug でないため、`AuthState` 側は derive できません。
> 上の `impl fmt::Debug` はそのためです。`pub` を増やしてエラーを消すのではなく、impl で埋める（§1.3 原則 3）。

`src/radiko/api/stream.rs` は `RadikoStreamRef.radiko_auth` を `auth: AuthState` に変え、
各操作で `let auth = self.inner.auth.current();` を 1 回だけ取って引き回します。
対象は `live_stream_url` / `timefree_stream_url` / `get_medialist_url_for_timefree` /
`get_hls_master_playlist_content_for_live` の 4 つです。
エラー報告の `with_context` の中で `http_client()` をもう一度読んでいる箇所
（`get_medialist_url_for_timefree` と `get_hls_master_playlist_content_for_live`）も、同じ `auth` を使います。

`src/radiko.rs` の `test_helper` は `OnceCell<Arc<RwLock<RadikoAuth>>>` を `OnceCell<AuthState>` にします。
`test_helper::radiko_stream` の `.await.clone()` は `AuthState: Clone` なのでそのまま通ります。

`src/radiko/api/auth.rs` の既存 live テスト 3 本（`init_area_free_client_smoke` /
`init_not_area_free_client_smoke` / `refresh_auth_test`）は `radiko_auth(...).await` の戻り値が
`AuthState` になるので、`auth_state.read().await.area_free()` → `radiko_auth(...).await.current().area_free()`
へ追随します。`#[ignore]` の理由文字列は変えません（§2.5）。

`RadikoAuth::refresh_auth`（`radiko/api/auth.rs`）は未使用になります。
`#[allow(dead_code)]` を足さず削除してください（AGENTS.md の規約: 抑制ではなく消す）。

> `port::RadikoClient` のシグネチャも、`recording/` も `command/` も変わりません。
> 変更が `radiko/` の中に閉じていることが、この Step の成果の一部です。

#### 9-F. 単一フライトを hermetic に検証する（3 テスト）

`RadikoAuth::init` はネットワークへ行くので、そのままでは束ねる挙動を検証できません。
`with_authenticator` が認証の作り直しをクロージャで受けているのはこのためです（trait は作っていない）。
テストは `RadikoAuthRef` を直接組めます（同じファイルに置いた利点）。

追加する 3 本（全文と `fake_auth` / `slow_authenticator` の定義は
[付録 B-3 §4.6](appendix/design-notes-b3.md)）:

- `refresh_deduplicates_concurrent_requests`: 5 件の同時 `refresh` に対し、認証は 1 回だけ走る
- `failed_refresh_keeps_current_generation`: 認証失敗は世代を進めず、依頼側が各自再試行する
- `current_is_a_stable_snapshot`: 取り出したスナップショットは古い世代のまま（= 1 操作は 1 世代）

```rust
// 代表: 単一フライトの検証（src/radiko/api/auth.rs の #[cfg(test)] に追加）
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
    for task in tasks { task.await??; }

    assert_eq!(calls.load(Ordering::SeqCst), 1);   // 5 件の同時依頼 → 認証は 1 回
    assert_eq!(state.current().auth_token(), "refreshed");
    Ok(())
}
```

3 本とも `#[ignore]` しません（ネットワークを使わない）。
hermetic 基準値は 31 → 34 passed になります。

> §3.5 の「テストのためだけに trait を作らない」と緊張します。ただし ① 本番の結線は 1 行のクロージャで
> 抽象型を増やしていない、② 単一フライトはネットワークを跨がないと観測できない挙動なので、
> seam を置かない選択は「9-C の失敗に気づかないまま採用する」ことになります。
> 実際に 9-C の失敗はこのテストで見つかりました。この比較を ADR の Alternatives に書いてください。

#### 検証

```sh
cargo test 2>&1 | tail -20
cargo clippy --all-targets 2>&1 | grep -c '^warning: '
cargo fmt --all --check
grep -rn "RwLock" src/radiko                    # 0 件
grep -rn "radiko_auth\.read()\|auth_state\." src/radiko   # 0 件
```

- 期待: 34 passed / 21 ignored（新規 3 本ぶん増える。`#[ignore]` の数は不変）、clippy 警告 0、fmt 差分なし。
- `grep -rn "RwLock" src/radiko` が 0 件であることが、変更が `radiko/` 内に閉じていることの証拠です
  （`port::RadikoClient` と `recording/` は変わりません）。
- live 確認（任意・JP IP と `.env` が必要）: `cargo test -- --include-ignored radiko::` で
  `refresh_auth_test` が通ること。認証往復が減っていることは `RUST_LOG=info` で観測できます。

#### チェックポイント

- [ ] 9-A の数値（書き込み経路 2 本以上 / 1 回の refresh で 4〜6 往復）を自分で数えてから進んだ
- [ ] 「`write()` が HTTP 1 往復ぶん待つ」を自分で再現した（付録 B-3 §3.3 の最小形）。
      対照として `sleep` を文の外へ移すと待ちが 0ms になることも確認した（= 原因は一時値の破棄位置）
- [ ] 9-B（世代の混在だけ直す）と 9-C 以降（所有の形を変える）を分けて実施した
- [ ] 9-C の actor 化を実際に書いてテストを失敗させ、その理由を説明できる
- [ ] 9-D で `watch` / `Mutex` / 世代番号を、要求ごとに分けて選んだ
- [ ] `radiko/` から `tokio::sync::RwLock` が消え、読み取りが同期関数になった
- [ ] 同時 `refresh` に対して認証が 1 回だけ走るテストがある
- [ ] 認証失敗時に現在の値を保持し、依頼側が再試行するテストがある
- [ ] 各操作が 1 世代のスナップショットだけを使っている（guard を取り直していない）
- [ ] `RadikoAuth::refresh_auth` を `#[allow(dead_code)]` で残さず削除した
- [ ] `port::RadikoClient` と `recording/` が変わっていない
- [ ] 「なぜ timefree の各段は actor にしないのか」を自分の言葉で説明できる
- [ ] 「なぜ `RecorderState` は actor で、`RadikoAuth` は actor ではなかったのか」を説明できる
      （軸は同じ。違いは状態の形 —— 逐次的に変わるコレクションか、まるごと置き換わる不変値か）
- [ ] 「なぜ `config` は `RwLock` のままなのか」を説明できる
      （読み手多数という点では同じ。決めるのは書き込み競合とロックで表現できない不変条件）
- [ ] `src/radiko/AGENTS.md` の記述（`auth_state` の説明）を実装と同じコミットで更新した

#### ADR に残すこと

- Decision: `RadikoAuth` の読み取りは `watch` で配信し、refresh は `Mutex` 直列化 + 世代番号による
  単一フライトで束ねる。`radiko/` から `RwLock` を消す。actor は使わない（部品が増える同じ保証を、
  より少ない部品で得るため）
- Context（事実と推測を分ける）:
  - 事実: 書き込み経路 2 本以上。`RadikoAuth::init` は 4〜6 往復。`get_medialist_url_for_timefree` は
    read を 3 回取り、1 個目が `.send().await` をまたぐ。tokio の `RwLock` は write-preferring + FIFO。
    実測で network 200ms → `write()` 待ち 195ms。
  - 推測: 世代の混在（lsid と auth token の別世代の組）が radiko 側でエラーになるか未検証。
    入れ子 read による相互待ちは窓が極小で、実運用では稀と見る。
- Alternatives:
  - A 9-B のみ（guard を 1 回に寄せる）。世代の混在と入れ子 read は消えるが、重複認証と取りこぼしが残る。最小コスト
  - B Step 8 と同じ naive actor 形（`mpsc` + `oneshot` + 1 タスク所有、handler 内で認証を await）。
    実測で失敗した（9-C: `left: 5 / right: 1`）。直列化はできるが依頼が溜まらず、認証も逐列になる
  - B2 spawn 版 actor（認証を task に逃がし、`select!` で rx と完了を同时在に待つ）。成立する。
    ただし task・`select!`・`in_flight` の寿命管理が増える。同じ保証をより少ない部品で得られる方を選んだ
  - C `Arc<RwLock<RadikoAuth>>` を保ったまま `refresh_auth` だけ `Mutex` で直列化する。
    取りこぼしは消えるが、世代の混在・入れ子 read・await をまたぐ guard 保持（= 測定された待ち）が残る
  - D 何もしない。現状のままだが、`RADYKO_CONCURRENCY` を上げると重複認証が積算で増える
  - E 単一フライトのテストのためだけの seam を避け、live テスト（`#[ignore]`）だけで検証する。
    9-C の失敗に気づけない
- Consequences: 認証の重複が 1 回に束なり、`RadikoAuth::init` 1 回 = 4〜6 往復が節約される。
  読み取りがロックを取らないので、測定された「write が HTTP 1 往復ぶん待つ」問題も消える
  （§3.3 / 9-A の実測）。一方で `AuthState` に手書き `Debug` が必要（`Authenticate` が Debug でないため）。
  テストのためにクロージャ seam を受け入れる
- 観察: timefree パイプラインの各段には所有する状態がなく、actor 化の適用対象外だった（付録 B-3 §2）。
  速度のボトルネックは `recording/hls.rs` の `collect_audio_segments` のセグメント逐次であり、
  それは actor ではなく並列度の話として本 Step の対象から外した。並列度とその上限（同時に飛ぶ HTTP の本数）は
  本編 Step 10 で扱う
- Reconsider when: radiko の認証レート制限に実際に引っかかったとき / 認証が 1 往復に減ったとき /
  `RADYKO_CONCURRENCY` を上げると決めたとき（重複と同時数が積算になるため、先に測る）/
  認証状態が部分更新される仕様になったとき（その場合は値の配信ではなくコマンド channel が再び合う）

---

### Step 10: 外向き HTTP の同時数を予算で束ねる

学習目標: `buffer_unordered(N)` が制限するのは「その段の仕事数」であって外向き I/O の本数ではないことを
実装から確かめる。入れ子の段は積算することを見つけ、全体を 1 箇所の予算（セマフォ）で束ねる。
あわせて「予算を入れれば段の数字は自由」ではないことも学ぶ（全部 1 にすると予算が飾りになる）。

> この Step は Step 9 の続きです。Step 9 は同じ経路を「ロック」の軸で見ました。
> この Step は「同時に飛ぶ I/O の本数」の軸で見ます。2 つは別物です。
> 段の分解・`buffer_unordered` の実装・18 箇所の一覧は [付録 B-4](appendix/design-notes-b4.md) にあります。

この Step で維持する外部挙動: CLI の出力・終了コード・録音結果。
`RADYKO_CONCURRENCY` の既定値（2）。予約ファイルの形式。

予測: `concurrent_timefree_downloads` が `buffer_unordered(2)` で、その内側の
`stream_timefree_medialist_urls` も `buffer_unordered(2)` なら、同時に飛ぶ HTTP は最大何本か。
また、program 段を `buffered(2)` に変えれば 2 本に収まるか。

> 答え: 同時に飛ぶ HTTP は構造上 `2 × 2 = 4` 本になり得ます。program 段を `buffered(2)` にしても減りません。
> `buffer_unordered` が束ねるのは「その段の future 数」で、各 future が内側でさらに並列を持つと積になるからです。
> さらに、`buffer_unordered(2)` は最初の poll で `max` まで内側ストリームを poll して future を起動します
> （`futures-util` の `BufferUnordered::poll_next`）。URL 段の 2 本目は実発火しており、
> 「段の数字 ≠ 実行時の同時数」です（詳細は [付録 B-4 §1](appendix/design-notes-b4.md)）。

#### 変更前（同じ定数を 2 段で使っている）

`src/recording/timefree.rs` は program 段の数を、そのまま URL 段へ渡しています。

```rust
// exec
self.concurrent_timefree_downloads(output_root_dir, timefree_programs, RADYKO_CONCURRENCY)

// concurrent_timefree_downloads（抜粋）
.map(move |program| { /* ... */ async move {
    shared_radiko_client.refresh_auth().await?;
    let program_id = this
        .download_timefree_program(output_root_dir, program, download_concurrency)  // ← 同じ数を内側へ
        .await?;
    Ok(program_id)
}})
.buffer_unordered(download_concurrency)
```

`src/radiko/api/stream.rs`（URL 段。同じ値がここでも `buffer_unordered` になる）

```rust
// stream_timefree_medialist_urls（抜粋）
futures::stream::iter(seek_times)
    .map(move |seek_time| { /* get_medialist_url_for_timefree */ })
    .buffer_unordered(download_concurrency)
    .boxed()
```

#### 10-A. 測る（書く前に数える）

| 問い | 実測 |
|---|---|
| `RADYKO_CONCURRENCY` は何箇所で使われているか | 3 箇所（timefree の program 段 + `discovery/resolver.rs` の 2 箇所）。timefree は同じ値を URL 段にも渡している（2 段で 1 定数を共有） |
| 段は入れ子か | timefree は入れ子（program → URL → segment）。resolver は入れ子ではない |
| URL 段は本当に 2 本同時に飛ぶか | 飛ぶ。`BufferUnordered::poll_next` が最初に `max` まで起動する（[付録 B-4 §1](appendix/design-notes-b4.md)） |
| 外向き HTTP は何箇所か | 18 箇所（hls 3 / stream 3 / auth 6 / program 3 / search 1 / station 2） |

> 実本数は自分で測ってください。`src/http.rs` の `in_flight()`（10-C）を acquire 直後に
> `tracing::debug!` で出し、`RUST_LOG=debug cargo run -- recorder` で観察できます（§1.3 原則 2 の実践）。

#### 10-B. 最小修正: 段の積を消す（予算はまだ無い）

変えるのは 1 行です。program 段（外側）の `RADYKO_CONCURRENCY` はそのままにし、
URL 段（内側）へ渡す値だけ 1 にします。

```rust
// 変更前（src/recording/timefree.rs — 番組ごとの処理）
let program_id = this
    .download_timefree_program(output_root_dir, program, download_concurrency)
    .await?;

// 変更後: URL 段は直列にする。並列なのは program 段だけ
let program_id = this
    .download_timefree_program(output_root_dir, program, 1)
    .await?;
```

`stream_timefree_medialist_urls` は受け取った値をそのまま `buffer_unordered` に渡すだけなので変更不要です
（1 が渡れば直列になります）。これで積算は消えますが、上限を決めているのはまだ「段の数字」です。
予算は「段に依らず 1 箇所で決まる上限」なので、次でそれを入れます。

> `download_concurrency` 引数が 1 固定になるなら、`RadikoClient` の port から引数を消す余地があります。
> port まで波及するので、この Step では呼び出し側で 1 を渡すに留めて構いません（ADR に残す）。

#### 10-C. 予算を導入する（全 18 箇所）

`src/http.rs`（新規。`src/time.rs` と同じ共有リーフ）

```rust
use std::sync::LazyLock;

use anyhow::{anyhow, Result};
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::RADYKO_CONCURRENCY;

// 0 だと全リクエストが永久待ちになる。コンパイル時に弾く。
const _: () = assert!(RADYKO_CONCURRENCY > 0);

/// 外向き HTTP の同時数（in-flight リクエスト数）の全体予算。
/// RAM でも TCP 接続数でもなく、radiko への礼儀として 1 箇所で決める。
static HTTP_BUDGET: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(RADYKO_CONCURRENCY));

/// 予算を 1 枚取る。**レスポンス本文を読み終えるまで保持する。**
pub(crate) async fn acquire() -> Result<SemaphorePermit<'static>> {
    acquire_with(&HTTP_BUDGET).await
}

/// テスト用の入口。自前の Semaphore を渡せるので、グローバルに触らずに検証できる。
pub(crate) async fn acquire_with(budget: &Semaphore) -> Result<SemaphorePermit<'_>> {
    budget
        .acquire()
        .await
        .map_err(|_| anyhow!("http budget semaphore has been closed"))
}

/// 今まさに飛んでいる本数（計測用）。available_permits は総数を超えない。
pub(crate) fn in_flight() -> usize {
    RADYKO_CONCURRENCY - HTTP_BUDGET.available_permits()
}
```

`src/lib.rs` に `mod http;` を追加します（`mod time;` と同じ公開範囲）。

> 注意: `in_flight()` は計測に使う関数です。計測ログを入れないなら関数ごと削除してください。
> 未使用のままだと `dead_code` 警告が出て、clippy 警告 0 の基準を割ります。
> `#[allow(dead_code)]` を足して黙らせないこと（AGENTS.md の規約: 抑制ではなく消す）。

##### 当てはめ方（代表例）

`src/recording/hls.rs` の `download_segment` では、permit は「送って、本文を読み終えるまで」保持し、id3 処理の前で落とします。

```rust
// 変更前
async fn download_segment(&self, segment_url: &str) -> anyhow::Result<Bytes> {
    let segment_response = self.inner.client.get(segment_url.to_string()).send().await
        .context("failed get segment")?;
    let segment_bytes = segment_response.bytes().await.context("failed get segment from response")?;
    id3::skip_id3_tag_bytes(segment_bytes).context("failed skip id3 tag bytes")
}

// 変更後
async fn download_segment(&self, segment_url: &str) -> anyhow::Result<Bytes> {
    let segment_bytes = {
        let _permit = crate::http::acquire().await?;
        let segment_response = self.inner.client.get(segment_url.to_string()).send().await
            .context("failed get segment")?;
        segment_response.bytes().await.context("failed get segment from response")?
    };
    id3::skip_id3_tag_bytes(segment_bytes).context("failed skip id3 tag bytes")
}
```

- 同じ形を外向き HTTP の全 18 箇所に当てはめます。ファイル別の一覧と、エラー分岐で本文を 2 回読む箇所の
  注意は [付録 B-4 §4](appendix/design-notes-b4.md) にあります。
- `reqwest::get`（`get_public_auth_key`）は `RequestBuilder` を持たないため、`reqwest::get(url).await?.text().await?`
  全体を permit の内側のブロックに入れます。
- 本文を 2 回読む箇所は両方とも permit の内側に入れます。外に出すと「送ったのに本文を読む間は予算外」になり、
  上限が守られません。

#### 10-D. 段の数字の意味が変わる（ここが判断どころ）

予算を入れると、実効値は次のようになります。

```text
実効同時数 = min( 予算 , 段が差し出せる試行数 )
```

| 段の設定 | 実効同時数 | 予算 2 の役割 |
|---|---|---|
| program 2 × URL 2 | 2 | 上限として働く（段が過剰供給） |
| program 2 × URL 1（10-B の状態） | 2 | 上限として働く（ちょうど効く） |
| program 1 × URL 1（全部 1 に潰す） | 1 | 使われない（飾り） |

「予算があるから段の数字は何でもよい」は誤りです。全部 1 にすれば上限は 1 になり、
予算 2 は一度も使われません。予算を効かせるには、どこか 1 段が予算以上を差し出せる必要があります。
このプロジェクトでは program 段（`RADYKO_CONCURRENCY`）をその役に残し、内側（URL 段）だけ 1 にします。

#### 10-E. 不変条件（これを崩すと止まります）

1. 取得はリクエストの直前、解放はレスポンス本文の読み終わり。
2. permit を保持したまま別の permit を取得しない。1 タスクが同時に持つのは最大 1 枚。
3. 取得失敗（セマフォ閉鎖）は `anyhow` で伝播する。`unwrap` を使わない。
4. `?` の早期 return でも permit は RAII で解放される。

2 が本質です。予算が枯渇して待つのは正常です。「permit を持つタスクが、別の permit の解放を待つ」
と循環して本当に止まります。この当てはめは 1 交換 = 1 枚なので循環しませんが、
将来この配置を崩すときに最も危険です（入れ子が必要になったら `acquire_many` で外側を 1 枚に束ねる）。

#### 検証

`src/http.rs` に hermetic テストを追加します（ネットワーク不要）。

```rust
#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::sync::Semaphore;

    use super::*;

    #[tokio::test]
    async fn acquire_blocks_beyond_the_budget() -> anyhow::Result<()> {
        let budget = Semaphore::new(2);
        let first = acquire_with(&budget).await?;
        let second = acquire_with(&budget).await?;

        // 3 本目は、どれか 1 枚が戻るまで進めない
        let third = tokio::time::timeout(Duration::from_millis(50), acquire_with(&budget)).await;
        assert!(third.is_err(), "the third acquire must wait for a permit");

        // 1 枚戻すと進む
        drop(first);
        let third = tokio::time::timeout(Duration::from_millis(500), acquire_with(&budget)).await??;
        drop((second, third));

        Ok(())
    }
}
```

```sh
cargo test 2>&1 | tail -20
cargo clippy --all-targets 2>&1 | grep -c '^warning: '
cargo fmt --all --check
# 予算を取り忘れた送信が残っていないか目視で突き合わせる（18 箇所）
grep -rn "\.send()\|reqwest::get(" src
```

- 期待: 35 passed / 21 ignored（新規 1 本ぶん増える）、clippy 警告 0、fmt 差分なし。
- 実測（live・JP IP が必要）: acquire 直後に `tracing::debug!(in_flight = crate::http::in_flight())` を出し、
  `RUST_LOG=debug cargo run -- recorder` でピークが 2 を超えないことを確認します。
  timefree 1 件の実時間を前後で比べます。

#### チェックポイント

- [ ] `buffer_unordered` が束ねるのは段の仕事数であって I/O の本数ではない、と説明できる
- [ ] program 段を `buffered(2)` にしても同時数が減らないことを実測またはコードで示した
- [ ] 外向き HTTP の全 18 箇所に予算を適用した（`grep` で取り忘れがない）
- [ ] permit を「本文を読み終えるまで」保持している（エラー分岐の `.text()` も内側）
- [ ] permit を保持したまま別の permit を取っている箇所が無い
- [ ] 段の数字を全部 1 にすると予算が飾りになる、と説明できる（10-D の表）
- [ ] 実測でピーク ≤ `RADYKO_CONCURRENCY` を確認した（未確認なら「未検証」と明記した）
- [ ] `#[allow(dead_code)]` を足して警告を消していない
- [ ] `in_flight()` を使わないなら関数ごと消した（未使用の dead_code 警告を残さない）

#### ADR に残すこと

- Decision: 外向き HTTP を 1 個のセマフォで予算化し、`RADYKO_CONCURRENCY` を唯一のノブにする。
  取得はリクエスト直前、解放は本文の読み終わり
- Context（事実と推測を分ける）:
  - 事実: program 2 × URL 2 × segment 1 の入れ子。URL 段は poll 時に 2 本目を実発火する
    （`BufferUnordered::poll_next` の実装）。`reqwest::Client` は複数作られる。外向き HTTP は 18 箇所
  - 推測 / 未検証: 実運用のピーク本数（live で測る）。予算 2 が timefree の所要時間に与える影響
- Alternatives:
  - A 段の数字を 1 に潰して内側を直列化する（予算なし）。先読み利得を失い、段を増やせばまた積算する
  - B `Arc<Semaphore>` を composition root（`command/recorder.rs`）から全 site へ明示的に渡す。
    依存が明示的でテストしやすいが、`new_radiko_client` の署名が port・テストへ波及する
  - C `reqwest::Client` のプール設定で抑える。クライアントが複数あるため全体を束ねられない
  - D 何もしない。積算のまま
- Consequences: 同時数が予算で予測可能になる。段の数字は「パイプライン深さ」に意味が変わる。
  グローバル状態（`LazyLock<Semaphore>`）が 1 つ増える。timefree の実同時数は最大 4 → 2
- Reconsider when: 複数バイナリ化 / クレート分割してグローバルを避けたくなったとき、
  radiko 側のレート制限仕様が判明したとき、`download_concurrency` 引数を port から外すと決めたとき

---

## 5. 落とし穴（やってはいけない）

- 一般的な Rust 構成や Clean Architecture をそのまま当てはめる。
- ファイル数・ディレクトリ数の増加を改善とみなす。
- 状態を持たないパイプライン段を actor にする。段が扱うのは「流れているデータ」で、所有すべき共有可変状態が
  ありません。`Stream` + `buffer_unordered` が既に Rust の非同期パイプラインで、actor にすると
  バックプレッシャ・エラー伝播・終了の合図を手で書き直すことになります（付録 B-3 §2）。
  Step 9 は「timefree を actor 化する」話ではなく、同じ経路上に残った `RadikoAuth` という状態の話です。
- 全外部依存に trait を作る / テストのためだけに抽象化する。
- `pub` を増やしてコンパイルエラーを解消する / 不要な `Arc<Mutex<_>>`・`clone` を足す。
  （逆に、競合している書き込み経路を `Arc<RwLock>` で抱いたまま放置するのも同じ落とし穴です。
  Step 8 は「測ってどちらを選ぶか」を決める話で、「ロックを全て排除」ではありません。）
- 実在しない将来要件を作る。
- 段の `buffer_unordered` の数字を増やして、積算を放置する。段の数字が束ねるのは「その段の仕事数」で、
  外向き I/O の本数ではありません。入れ子の段は積になります（Step 10 / 付録 B-4）。
- 既存動作を確認せずファイルを移動する。
- 不採用案を説明せず、コンパイル成功だけで完了とする。

---

## 6. 検証コマンドと基準値

- 出発点の基準値（開始時点、28 passed / 21 ignored）は
  [§2.2](#22-ソース規模と検証の基準値開始時点の実測) にあります。
- 現在（Step 0〜8 実施済み）の hermetic 基準値は 31 passed / 21 ignored（2026-10-12 実測）です。
- 各 Step の前後で比較するコマンドの一覧は [Step 7](#step-7-検証と-adr) にあります。
- Step 9 で単一フライトとスナップショットのテストを 3 本追加するので、Step 9 以降は 34 passed / 21 ignored。
  Step 10 で予算のテストを 1 本追加するので、Step 10 以降は 35 passed / 21 ignored が新しい基準値になります
  （Step 0 と同じ流儀で、追加したテストの数を Step 本文に明記します）。
- 未検証の範囲: `cargo test -- --include-ignored`（live）、Docker ビルド、OTel / Jaeger。

---

## 7. ADR テンプレート（設計判断記録）

```markdown
## ADR-<番号>: <題名>
- Context: 背景・制約（事実と推測を分ける）
- Decision: 選んだこと
- Alternatives: 不採用にした選択肢と、その理由
- Consequences: 良い面・悪い面
- Reconsider when: 将来この判断を再検討すべき条件
```

`Reconsider when` は必ず残し、将来の自分が再判断できるようにしてください。記入先は [decisions.md](decisions.md) です。

---

## 付録と関連文書

- [decisions.md](decisions.md): 各 Step の設計判断（ADR）を記録する
- [付録 A: 参照資料マップ](appendix/references.md): awesome-rust / The Book / API Guidelines / Cargo Book 等の一次ソース
- [付録 B: 横断的な設計メモ](appendix/design-notes.md): 値オブジェクト・境界づけられたコンテキスト・シリアライズ・状態の排他
- [付録 B-2: `RecorderState` の Actor 化ガイド](appendix/design-notes-actor.md): 本編 Step 8 の詳説。`mpsc` / `oneshot` の実装例とロックとの対比
- [付録 B-3: 状態とデータの流れを分けるガイド](appendix/design-notes-b3.md): 本編 Step 9 の詳説。`RadikoAuth` を actor 化してみた失敗の経過と、`watch` + 単一フライトへ選び直す判断。パイプライン段を actor にしない理由もここで扱う
- [付録 B-4: 外向き I/O の同時数を予算で束ねるガイド](appendix/design-notes-b4.md): 本編 Step 10 の詳説。`buffer_unordered` が何を制限するかの正確な定義、積算と `min(予算, 段の積)`、セマフォの不変条件、18 箇所の当てはめ
- [付録 C: なぜオニオン維持を採らないか](appendix/alternatives.md): 対比と再検討条件
- [reviews/](../reviews/index.md): 現状の指摘の原文（原則と行番号の出典）
