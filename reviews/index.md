# radyko 教育型コードレビュー（プロジェクト全体）

> **凍結スナップショット**: 本レビューはリファクタ開始前（`c9a51ec` 付近、2026-10 時点）の構成・行番号に基づきます。
> 当時の `cargo test` は **22 passed / 17 ignored**、`src/` は layer-first（`application/` / `domain/`）でした。
> その後 Step 0〜8 を実施して feature-first へ移行し、指摘の多くは解消済みです（現行は 31 passed / 21 ignored）。
> **行番号・ファイルパスは現行と一致しません。** 原則と「なぜ」の索引として読み、最新の所在は現行ソースで確認してください。

レビュー対象: `src/` 配下 60 ファイル・約 5,300 行（当時）。`cargo build` / `cargo test` はグリーン（22 passed, 17 ignored: radiko API に依存）。本レビューは「直すこと」より「学んでもらうこと」が目的なので、各指摘には**原則と「なぜ」**を添えています。

> **awesome-rust 連携**: 本レビューの各指摘は、[docs/appendix/references.md](../docs/appendix/references.md) にキュレーションした awesome-rust（rust-unofficial/awesome-rust）由来のベストプラクティスに基づきます。各章の「なぜ」では The Book / Rust API Guidelines / Rust Design Patterns / clippy / Rust Security Handbook 等の一次ソースを名前で引用しています。行番号は当時のソースで再照合済みです。

- [ドメイン層レビュー](./domain.md)
- [アプリケーション層レビュー](./application.md)
- [HLS 実装レビュー](./hls.md)
- [radiko API アダプタレビュー](./radiko_api.md)
- [インフラ・CLI・横断レビュー](./infrastructure_cli.md)

---

## TL;DR サマリ

### レベル:必須（修正推奨）の最重要指摘

1. **外部 API 応答に対する panic** — `src/radiko/api/auth.rs:91`, `:120`, `:124`, `:129` で `panic!` / `.unwrap()` を使い、radiko サーバーのレスポンス次第でアプリが即死する。外部 I/O の失敗は「ありえる」ので `Result` で伝播させるべき。
2. **設定読み込みエラーの握りつぶし** — `src/application/config.rs:116` で `let _ = reader.read_to_string(...)` が I/O エラーを捨てている。失敗すると「ファイルを読めなかった（読めない理由も不明）」状態のまま解析エラーとなる。
3. **録音予約ファイルの削除が部分文字列一致** — `src/infrastructure/file_reserved_program_repository.rs:58` の `line.contains(...)` は別番組を誤削除する恐れがあり、かつ全量書き換えは非アトミック（クラッシュで破損）。
4. **クリーンアーキテクチャの依存逆転** — 複数箇所で `domain` 層が `application` 層（`RadikoClient` port / `RecordingDurationBufferConfig`）へ直接依存しており、AGENTS.md が謳う「依存は内向き」に反している。

### 良かった点（教育的に良い判断）

- **クレデンシャルに `secrecy::SecretString` を使い、平文 String でログ出力していない**（`credential.rs`）。セキュリティ意識が高い。
- **HLS の ID3 タグ解析**（`hls.rs:skip_id3_tag_bytes`）が仕様（syncsafe 整数・フッタ 0x10）に正確に準拠しており、詳細な MEMO コメントが残っている。
- **`secrecy`・`ProgramId` の一部等価性（`Programid` 同士の一致判定）や、`StartBuffer`/`EndBuffer` の型による意図の可視化**（ドメインで単位を型にする）が良い。
- **`AudioSegments::flush` の reverse+pop のソート手法**は読みにくいが、テスト（`flush_entries_in_ascending_sequence_order`）がそれを裏付けている。
- **大量に `#[ignore]` されていても、radiko API に依存するスモークテストを残している**ことは、外部依存の変更検知という価値がある。

### 主な推奨レベル指摘（概要）

- 重複した `Filter` enum（`domain/search.rs` は完全に未使用）、`RadikoStation`（`#[allow(dead_code)]`）、不要なコメントアウトが残存。
- `reqwest::Client` を毎回 `new()` している（接続プールの再利用がない）。
- `domain` の `Program` に暗黙のスリープ（`wait_for_live_on_air`）や `sleep` が I/O を伴う。

---

## 構成・使い方

各ファイルは対象レイヤーごとに `##` セクション（観点）と、その中の各項目（問題箇所 / 問題の説明 / 原則と「なぜ」/ レベル / 修正例）で構成しています。まず `index.md`（本ファイル）の TL;DR で全体像をつかみ、気になるファイルを読んでください。

**修正例について:** 学習目的のため、ほぼ全項目に「変更前 → 変更後」が分かる具体的なコード例を付けています。複数ステップが必要なもの（例: 依存逆転の解消）は Step 1 / Step 2 に分け、呼び出し側まで含めて**前後の全体像が追える**ようにしています。コード例は「修正の型」なので、必ず AGENTS.md の規約（クリーンアーキテクチャ、`jiff`、`anyhow` 等）に沿って自分のコンテキストに翻訳してください。

レベル凡例:

- **必須** = 修正強く推奨（バグ・堅牢性・セキュリティ・設計違反）
- **推奨** = 品質向上のための改善
- **提案** = 任意（好み・リファクタ余地）
