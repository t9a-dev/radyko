# インフラ・CLI・横断レビュー（src/infrastructure, src/cli, src/command, src/telemetry, src/lib, src/main）

> 参照: 本レビューの指摘は awesome-rust 由来のベストプラクティス（[docs/appendix/references.md](../docs/appendix/references.md)）に基づきます。行番号は実ソース（build/test グリーン）と再照合済みです。

---

## エラー処理・堅牢性

### src/infrastructure/file_reserved_program_repository.rs:54-64 — 削除が部分文字列一致（レベル:必須）
- **問題:** `delete_reserved_program` で `line.contains(&program_id.to_string())` によりファイルの各行を **部分文字列**で判定して削除する。
- **原則と「なぜ」:** 行の形式は `station_id start_at end_at # info` で、`program_id.to_string()` は `station_id start_at end_at` になる。ここを `contains` で探すと、別番組の `info` 部分が偶然この文字列を含む場合に誤削除が起きうる。また「`station_id`+時刻」は未整形な情報。削除は「行全体を確実に識別できるキー」でマッチすべき。加えて全量書き換えは**非アトミック**で、`fs::write` の途中でクラッシュするとファイルが壊れる（壊れた行が後続の `parse_from_string` を壊す）。「一時ファイル→rename」はプレーンファイルの原子的置換の定石で、Rust Cookbook の「[ファイルを原子的に置換する](https://rust-lang-nursery.github.io/rust-cookbook/file.html)」や POSIX の rename(2) の挙動に基づきます。Durability まで求めるなら `fsync` も併用します。
- **修正例（行全体の構造を把握して判定 + 原子的置換）:**

  ```rust
  fn delete_reserved_program(&self, program_id: ProgramId) -> anyhow::Result<()> {
      let current = fs::read_to_string(self.reserved_state_file_path.clone())?;
      let target = program_id.to_string();

      // 行の先頭（コメント '#' の前）が「一致対象の program_id そのもの」かで判定する。
      // 各行は "LFR 20260101000000 20260101010000 # タイトル" の形式。
      let kept = current
          .lines()
          .filter(|line| {
              let main = line.split('#').next().unwrap_or_default().trim_end();
              main != target
          })
          .collect::<Vec<_>>()
          .join("\n");

      // 原子性: 一時ファイルに全文を書き、rename で置き換える。
      // 途中でクラッシュしても元ファイルは壊れない（古いまま残る or 新しいのに完全に置き換わる）。
      let tmp = self.reserved_state_file_path.with_extension("tmp");
      fs::write(&tmp, kept)?;
      fs::rename(&tmp, &self.reserved_state_file_path)?;
      Ok(())
  }
  ```

  補足: 現在の `save_reserved_programs`（:31-52）も「読んで→重複フィルタ→append」の NON-ATOMIC なので、同じ temp+rename のパターンに揃えると安心。`raw` マッチの代わりに `ProgramId::parse_from_string` で全行をパースして比較する方式（ただし部分文字列ではなく行丸ごと）も、より構造的で強固。

### src/infrastructure/file_reserved_program_repository.rs:16 — `create_new` の結果を握りつぶす（レベル:推奨）
- **問題:** `let _ = fs::File::create_new(...)` で、ファイルが既に存在する場合のエラー結果を捨てている。
- **原則と「なぜ」:** `create_new` は「既に存在したら Err」を返す。2 回目以降は常に Err になり、それを無視している。意図は「存在しなければ作る」なら `open` の `create` モードか、エラーを区別して扱うべき（`AlreadyExists` は許容、それ以外は返す）。`Result` の無視は「サイレントにバグを隠す」典型（Rust Cookbook のエラー処理参照、application.md の config.rs 指摘と同根）。
- **修正例:**

  ```rust
  pub fn new_file_reserved_repository(
      reserved_state_file_path: PathBuf,
  ) -> Arc<dyn port::ReservedProgramRepository> {
      // ファイルが無ければ作成（既に有れば普通に開ける）。create_new じゃなく create にする。
      if let Some(parent) = reserved_state_file_path.parent() {
          std::fs::create_dir_all(parent).expect("failed to create reserved state dir");
      }
      std::fs::OpenOptions::new()
          .create(true)
          .write(true)
          .open(&reserved_state_file_path)
          .expect("failed to create reserved state file");
      Arc::new(FileReservedProgramRepository { reserved_state_file_path })
  }
  ```

  `create_new` の「存在したら失敗」を意図した振る舞いにするなら、`match std::fs::File::create_new(...)` で `AlreadyExists` は握りつぶし、**それ以外のエラーは返す**形にすると「予期しない失敗」だけが表面化する。

### src/infrastructure/file_reserved_program_repository.rs:31-52 — 保存が「読んで→追記」でロックなし（レベル:推奨）
- **問題:** `save_reserved_programs` は既存内容を全部読んで→重複除外→`append` で追記する read-modify-write だが、ファイルロックがないため、複数タスク（並行ダウンロード等）が同時に書くと競合し得る。
- **原則と「なぜ」:** 現在は `RecorderState` のインメモリ `HashSet` で排他しているので実運用では守られているが、リポジトリ単体では安全性を保証できない。「境界で正しく排他する（in-memory + repository は単一アクセス）」という設計契約を明示するか、ファイル自体を原子的操作にするか、どちらかをコメントで決める。
- **修正例（契約としてのコメント + 原子的書き込み）:**

  ```rust
  // save_reserved_programs は「既存内容 + 新規分」を読み取ってから追記する read-modify-write。
  // 呼び出し側 RecorderState が RwLock で直列化されている前提。リポジトリ単体で
  // 並行アクセスを許容したい場合は保存を temp+rename の全量置換に変えること。
  fn save_reserved_programs(&self, programs: &[Program]) -> anyhow::Result<()> {
      let existing = ProgramId::parse_from_string(fs::read_to_string(&self.reserved_state_file_path)?)?;
      let new_ids: HashSet<_> = programs.iter().map(|p| p.program_id()).collect();
      let only_new = existing.into_iter().filter(|id| !new_ids.contains(id)).collect::<HashSet<_>>();

      // 全量を 1 回の fs::write で置き換える（temp+rename にすればさらに安全）
      let mut content = only_new
          .iter()
          .map(|id| id.to_string())
          .collect::<Vec<_>>()
          .join("\n");
      if !content.is_empty() { content.push('\n'); }
      fs::write(&self.reserved_state_file_path, content)?;
      Ok(())
  }
  ```

  「契約」として書き留めるだけでも、将来の別チーム/別手段からの呼び出しに対する防波堤になる。

---

## 設計・構造

### src/command/rule.rs:27-38 と src/command/search.rs:15-27 — 標準出力の処理が重複（レベル:推奨）
- **問題:** rule と search が、同じ「`BufWriter` で stdio をロックして `writeln!` で番組情報を出す」ロジックと、ほぼ同一の長いコメントの**複写**をしている。
- **原則と「なぜ」:** 重複は変更箇所の増大。コメントは「なぜ `writeln!` を使うか」の教育的説明として価値があるが、共通ヘルパーに抽出すれば 1 箇所で直せて、コメントも 1 回書けばよい。
- **修正例:**

  ```rust
  // command/mod.rs または共通 util に 1 箇所
  /// println!: for ループ内で呼ぶと毎回 stdio をロックする。
  /// writeln!: 一度ロックしてバッファへ書き溜め、最後に 1 度フラッシュする。
  /// 番組は 100 件前後なので性能差は小さいが、「まとめて書く」クセとしてこの形を使う。
  pub fn write_programs_to_stdout(programs: Vec<Program>) -> anyhow::Result<()> {
      let stdout = io::stdout();
      let mut writer = BufWriter::new(stdout.lock());
      for program in programs {
          writeln!(writer, "{}", program.info())?;
      }
      writer.flush()?;
      Ok(())
  }
  ```

  ```rust
  // rule.rs / search.rs はどちらも
  write_programs_to_stdout(programs)?;
  ```

  これで「なぜ BufWriter を使うか」という教育的コメントが 2 箇所に散らばらない。`search.rs` は `Vec<Program>` しか持っていないので、両者の出力対象も揃って見通しが良くなる。

### src/command/recorder.rs:23-52 — 無限ループ内の並行処理ライフサイクル（レベル:推奨）
- **問題:** `loop` 内で `exec_reserve_programs`（番組ごとに `tokio::spawn` で録音予約）と `exec_download_timefree` を再帰的に実行するが、spawn したタスクの完了を待たない（fire-and-forget）。さらに `exec_download_timefree` のたびに `reqwest::Client::new()`（:90）を生成する。
- **原則と「なぜ」:** ループが「常駐デーモン」である以上、spawn の待ち合わせは意図的（予約を裏で走らせつつループを回す）と読める。ただし、ループ毎に無限に spawn が積み上がらないよう、タスクの追跡・制限があると安全。`JoinSet` は tokio の標準 API（[tokio::task::JoinSet](https://docs.rs/tokio/latest/tokio/task/struct.JoinSet.html)）で、タスクの結果回収・上限管理に適しています。
- **修正例（`JoinSet` でタスク数を制限・異常を拾う構造の提案）:**

  ```rust
  // recorder.rs のループ部（方針の例）
  let mut recordings = tokio::task::JoinSet::new();

  loop {
      exec_reserve_programs(...).await?;
      exec_download_timefree(...).await?;

      // 完了した録音タスクの結果を回収。タスクのずさんな積み残しを防ぐ。
      while recordings.join_next().await.is_some() {
          // 完了分はここで拾って error! を出せる
      }

      reserve_schedule_update_interval.tick().await;
      if let Err(e) = app_state.reload_config(args.config.config_path.clone()) {
          error!("error reload config: {:#?}", e);
      }
  }
  ```

  無闇に直す必要はない（現状実用的）が、「spawn したタスクの死活と個数をどう管理するか」を常に考えるのは、並行デーモンの基本。少なくとも `reqwest::Client` は共有にするとプールが効く。

### src/cli.rs:18-19 — `log_level: Option<String>` + `default_value = "info"`（レベル:提案）
- **問題:** `default_value = "info"` を付けているのに型が `Option<String>` で、デフォルトがあるので常に `Some`。
- **原則と「なぜ」:** 「常に値が入る」のに Option で受けるのは不整合。Rust API Guidelines の **C-OPTION（Option は値が欠ける可能性があるときだけ使う）** と、clippy の `clippy::unnecessary_wraps` が類似の注意を促します。
- **修正例:**

  ```rust
  // 変更前
  #[arg(short('l'), long, default_value = "info")]
  pub log_level: Option<String>,
  // 変更後: デフォルトがあるなら Option でなくただの String
  #[arg(short('l'), long, default_value = "info")]
  pub log_level: String,
  ```

  呼び出し側（cli.rs:71）も `init_telemetry("radyko_cli", Some(&cli.log_level))` が `init_telemetry("radyko_cli", Some(&cli.log_level))` の形のままでも動くが、`Some` を剥がして `init_telemetry(..., &cli.log_level)` と素直になる。**「値が常にある」なら Option は不必要な層**。

### src/telemetry.rs:39-71 — OTLP 設定の有無で subscriber 構築を分岐（レベル:推奨）
- **問題:** `init_telemetry` が「OTLP あり」と「なし」で別々の `Registry` を組んで `set_global_default` している。エラー時（:53-70）も同様の構築が 3 つに分岐。
- **原則と「なぜ」:** 条件で subscriber 構成が変わるのは避けられないが、共通の「fmt レイヤー + env_filter」を共通化し、OTLP レイヤーを Option で差し込むと分岐が減り見通しが良くなる。`set_global_default` の `.expect` は「既に初期化済み」だと panic になり得るため、`Result` 化が望ましい。
- **修正例（差し込み式に再構成）:**

  ```rust
  pub fn init_telemetry(service_name: &str, level_arg: Option<&str>) -> Option<SdkTracerProvider> {
      let env_filter = build_env_filter(level_arg)?;   // 失敗時は None を返す

      // OTLP が有効な場合だけ provider を作り、telemetry レイヤーを差し込む
      let (provider, otlp_layer) = match init_tracer(service_name) {
          Ok((tracer, provider)) => (Some(provider), Some(OpenTelemetryLayer::new(tracer))),
          Err(err) => {
              eprintln!("OpenTelemetry disabled: {err}");
              (None, None)
          }
      };

      let fmt_layer = fmt::Layer::default()
          .with_timer(tracing_subscriber::fmt::time::LocalTime::rfc_3339())
          .with_ansi(true)
          .with_test_writer();

      let subscriber = Registry::default()
          .with(env_filter)
          .with(fmt_layer)
          .with(otlp_layer);   // Option を直接 with に渡せる
      tracing::subscriber::set_global_default(subscriber)
          .expect("failed to install global subscriber (already initialized?)");

      provider
  }
  ```

  `Option<Layer>` を `with` に渡せる（`subscriber` の `Option` 実装がある）ので、OTLP の有無によるユニークな分岐を消せる。ただしシングルトンである以上、`set_global_default` が「2 回目は Err」を返すことは起き得る（テストで複数回呼ぶ場合）。対応が必要なら `OnceCell` やテスト用の stat と合わせる。

---

## 可読性・命名

### src/application/utils.rs:16 — typo `formated_now_in_tz_tokyo`（レベル:提案）
- **問題:** `formated` は `formatted` が正しい綴り。またこの関数は呼び出し元が見つからない（未使用）。
- **原則と「なぜ」:** スペルミスは検索を妨げる。正しい綴りに揃え、未使用なら削除を検討。
- **修正例:**

  ```rust
  // 変更前: pub fn formated_now_in_tz_tokyo()
  // 変更後: pub fn formatted_now_in_tz_tokyo()  （未使用なら削除も検討）
  ```

### src/command/recorder.rs:17-18 — `#[tracing::instrument(... skip(args))]`（肯定的）
- **肯定的:** `args`（設定パス等）を instrument ログからスキップし、構造全体をログに出力しない配慮が良い。`recorder_state` の非表示も意図的（コメント :17）。

---

## テスト（横断）

### `#[ignore]` の使い分け（肯定的 & 指摘）
- **肯定的:** radiko API 依存・エリアフリー会員依存のテストを `#[ignore]` で分離し、デフォルトの `cargo test` がオフラインで完結するようにしている。外部依存を CI のブロッカーにしない判断は良い。
- **指摘（レベル:推奨）:** `state.rs` の予約テストなど、**ファイル I/O しか使わない**テストまで `#[ignore]` されているものがある。`ignore` は「本当に radiko API / 認証情報が要るもの」に限定し、純粋ロジックは通常実行に含めると、自動検証の網が広がる（application.md の修正例参照）。

---

## セキュリティ

### main.rs / telemetry のデバッグ出力（肯定的）
- **肯定的:** `main.rs` はエラーを標準エラーに出力し、ログレベルをデフォルトで info（dev）/error（release）と、環境により調整している（telemetry.rs:22-26）。`format!("{:#?}")` で構造化エラーを出しつつ、クレデンシャルを直接出していない配慮がある。
- **補足（レベル:提案）:** `main.rs:16` の `eprintln!("error: {:#?}", err)` は `anyhow::Error` を `{:#?}` で出すと**バックトレースも含めて詳細**に出る。ローカルでは有益だが、execute される環境ではログ(syslog/OTLP)と二重になる点だけ注意。単純な `{:#}`（メッセージ）で出し、詳細は `RUST_BACKTRACE` に譲る選択肢もある。

```rust
// main.rs の現状（良い）
if let Err(err) = cli::run().await {
    eprintln!("{err:#?}");   // 構造化エラー
    std::process::exit(1);
}
```