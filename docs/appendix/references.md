# 付録 A: 参照資料マップ

本編 §4 の各 Step が根拠にする一次ソースへの索引です。深く学ぶときにここから辿ってください。
「Rust らしいから」ではなく、どの参照経路・どの不正状態・どの変更コストが変わるかで説明するために使います。

## 1. 言語・Cargo・API 設計（一次ソース）

| 資料 | 該当概念 | 主に使う Step |
|---|---|---|
| [The Rust Programming Language](https://doc.rust-lang.org/book/) | 所有権・借用、モジュール、package/crate、テスト | §3, Step 1・2・4 |
| [The Rust Reference — Visibility](https://doc.rust-lang.org/reference/visibility-and-privacy.html) | `pub` / `pub(crate)` / `pub(super)` / `pub(in …)`、参照経路 | Step 2 |
| [The Cargo Book — Workspaces](https://doc.rust-lang.org/cargo/reference/workspaces.html) | `members` / `default-members` / 継承 / 共有 target | Step 6, Step 6-B |
| [The Cargo Book — Dependency Resolution](https://doc.rust-lang.org/cargo/reference/resolver.html) | resolver "3"（edition 2024 の既定） | Step 6, Step 6-B |
| [The Cargo Book — Project Layout](https://doc.rust-lang.org/cargo/guide/project-layout.html) | `src/` `tests/`、テスト実行時の作業ディレクトリ | Step 0・3, Step 6-B（`tests/` の配置） |
| [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/) | `pub` 最小化、命名、getter は借用を返す（C-GETTER） | Step 2・4 |
| [Rust Design Patterns](https://rust-unofficial.github.io/patterns/) | newtype、コンストラクタ、`From`/`TryFrom` | Step 4 |
| [tokio](https://docs.rs/tokio/latest/tokio/sync/) — `sync`（`mpsc` / `oneshot` / `watch` / `Mutex` / `Semaphore`） | actor 化のコマンド channel、単一フライト、I/O の予算 | Step 8・9・10 |
| [Clippy](https://doc.rust-lang.org/clippy/usage.html) | `unused_async`、`manual_let_else` 等の一次ソース | Step 5 |
| [rust-analyzer](https://rust-analyzer.github.io/book/features.html) | Rename / Auto Import / Code Action | Step 3 |

> 【仕様】= 言語・コンパイラの挙動（変えられない）、【推奨】= 公式資料の推奨（趣味プロジェクトに必須ではない）、
> 【提案】= このプロジェクトへの設計提案（代替案があり得る）。

## 2. awesome-rust 由来のクレート・ツール

radyko が採用中のクレート（`tokio` / `reqwest` / `clap` / `jiff` / `tracing` / `serde` / `secrecy`）は
[rust-unofficial/awesome-rust](https://github.com/rust-unofficial/awesome-rust) の Libraries にも掲載されています。
「採用は自分の設計判断」であることを意識するために参照します。

| 分類 | 候補 | radyko での扱い |
|---|---|---|
| テスト | [insta](https://insta.rs/)（導入済） / [cargo-nextest](https://nexte.st/) / [proptest](https://proptest-rs.github.io/proptest/) | config 解析は insta。不変条件は proptest の発展課題 |
| HTTP モック | [httpmock](https://github.com/alexliesenfeld/httpmock) / [mockito](https://github.com/lipanski/mockito) | `#[ignore]` で分離済み。過剰抽象化に注意 |
| 静的解析 | [cargo-audit](https://github.com/rustsec/rustsec) / [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) | 依存の健全性（CI 追加は発展） |
| 結合度 | [cargo-coupling](https://github.com/nwiizo/cargo-coupling) | 依存の向きは可視性と `grep` で確認する方針（数値化はしない）。package 単位で見たいときの発展 |

> 学習の観点からは、テスト目的だけのために trait や抽象化を増やすのは避けます。radyko は
> `#[ignore]` と純粋ロジックの分離で、無料でオフライン検証できる状態を既に持っています。

## 3. 各 Step と参照先の対応

| Step | 主な参照先 |
|---|---|
| 0 振る舞いの固定 | The Book（テスト）、insta |
| 1 依存方向 | The Book（モジュール）、Rust Design Patterns（DIP） |
| 2 公開 API | The Reference（Visibility）、API Guidelines |
| 3 機能で切る | The Book（package/crate/module）、Cargo Book（Project Layout） |
| 3-B `foo.rs` 方式へ統一 | The Book（モジュールのファイル配置）、Cargo Book（Project Layout） |
| 4 型 | Rust Design Patterns（newtype）、API Guidelines（C-GETTER） |
| 5 エラー | The Book（To panic! or Not to panic!）、Clippy |
| 6 Workspace | Cargo Book（Workspaces / Resolver） |
| 6-B 3 クレートへ切る（学習用） | Cargo Book（Workspaces / Project Layout）、The Reference（Visibility） |
| 7 検証と ADR | 各 Step の一次ソース、`docs/decisions.md` |
| 8 状態の排他制御の対比 | tokio `sync`（`mpsc` / `oneshot` / `watch`）、付録 B-2 |
| 9 `RadikoAuth` の状態 | tokio `sync`（`watch` / `Mutex`）、付録 B-3 |
| 10 外向き I/O の予算 | `futures::StreamExt`（`buffered` / `buffer_unordered`）、tokio `sync::Semaphore`、付録 B-4 |

## 4. 更新方針

- 新しいトピックを足すときは、必ず上の表で示した**一次ソース**へリンクし、「採用・不採用の理由」を ADR に残す。
- リンク先は `awesome-rust` の当該カテゴリから辿り直して更新する。
- この付録は索引です。本編や他付録へ内容をコピーしない（単一情報源）。
