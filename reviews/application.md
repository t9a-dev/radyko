# アプリケーション層レビュー（src/application）

対象: `config.rs`, `state.rs`, `types.rs`, `program_selector.rs`, `search_programs.rs`, `audio_segments.rs`, `credential.rs`, `utils.rs`, `usecase/*`

> 参照: 本レビューの指摘は awesome-rust 由来のベストプラクティス（[docs/appendix/references.md](../docs/appendix/references.md)）に基づきます。各「なぜ」には一次ソース（Rust Cookbook / API Guidelines / Design Patterns / clippy 等）を名前で引用しています。行番号は実ソース（build/test グリーン）と再照合済みです。

---

## 設計・構造

### src/application/config.rs:114-119 — 設定解析の I/O エラーを握りつぶしている（レベル:必須）
- **問題:** `let _ = reader.read_to_string(&mut buf);` で読み込み結果を捨てている。
- **原則と「なぜ」:** I/O は常に失敗し得る（パーミッション、ディスク、エンコーディング）。返り値を無視すると、ファイルが読めないとき何も読めないまま `buf` 空で TOML 解析が走り、「Eof while parsing a value」のような**誤解を招くエラー**になる。`?` で伝播させれば `io::Error` がそのまま報告される。`Result` は「失敗を捨てない」ためにある。Rust Cookbook の「[ファイル読み書きとエラー処理](https://rust-lang-nursery.github.io/rust-cookbook/file.html)」や The Book の [`Result` を返す関数](https://doc.rust-lang.org/book/ch09-02-recoverable-errors-with-result.html)が基本です。返り値を `let _ =` で捨てると clippy の `let_underscore_*` / `ignored_unit_patterns` 系も注意を促します。
- **修正例:**

  ```rust
  // 変更前
  pub fn parse<R: std::io::Read>(mut reader: R) -> anyhow::Result<Self> {
      let mut buf = String::new();
      let _ = reader.read_to_string(&mut buf);   // ← エラーが消える
      Ok(toml::from_str::<Self>(&buf)?)
  }

  // 変更後: I/O エラーと TOML エラーを明確に区別してメッセージに出す
  use anyhow::Context;

  pub fn parse<R: std::io::Read>(mut reader: R) -> anyhow::Result<Self> {
      let mut buf = String::new();
      reader
          .read_to_string(&mut buf)
          .context("failed to read config from reader")?;
      toml::from_str::<Self>(&buf).with_context(|| format!("invalid toml: {buf:#?}"))
  }
  ```

  `anyhow::Context` を `?` に挟むと「どの段階（読み込みか解析か）で失敗したか」がエラーチェーンに出る。デバッグの入口が一気に良くなる。

### src/application/config.rs:126-142 — `collect_program_selectors` が `self` のフィールドを clone（レベル:推奨）
- **問題:** `match self.keywords.clone()` / `self.rules.clone()` と、フィールド全体を clone してから消費している。
- **原則と「なぜ」:** この関数は `AppState::reload_config` のたびに呼ばれる。セレクタ生成のために `HashMap<Station, Vec<String>>` 全体を何度も clone するのは無駄で、かつ「なぜ clone しているか」が読み手に伝わらない。
- **修正例（消費 API に変える。呼び出し側が一時クローンしない）:**

  ```rust
  // 変更前: keywords / rules を clone して match
  pub fn collect_program_selectors(&self) -> anyhow::Result<Vec<ProgramSelector>> {
      let mut selectors = Vec::new();
      if self.keywords.is_none() && self.rules.is_none() {
          warn!("keywords and rules config is empty");
          return Ok(selectors);
      }
      match self.keywords.clone() {
          Some(keywords) => selectors.extend(keywords.into_program_selectors()),
          None => info!("keywords not found."),
      }
      match self.rules.clone() {
          Some(rules) => selectors.extend(rules.try_into_program_selectors(None)?),
          None => info!("rules not found."),
      }
      Ok(selectors)
  }

  // 変更後: 参照で覗いて必要な分だけクローン。情報ログは関数の責務から外して呼び出し側に任せる
  pub fn collect_program_selectors(&self) -> anyhow::Result<Vec<ProgramSelector>> {
      let mut selectors = Vec::new();
      if let Some(keywords) = self.keywords.as_ref() {
          selectors.extend(keywords.clone().into_program_selectors());
      }
      if let Some(rules) = self.rules.as_ref() {
          selectors.extend(rules.clone().try_into_program_selectors(None)?);
      }
      Ok(selectors)
  }
  ```

  `match Some(x) => ... None => info!(...)` の形は「値がないときの情報ログ」が本体処理に混ざって読みにくい。`if let` で処理すると「あったら処理」だけに集中できる。

### src/application/state.rs:38-50 — `build_from_recorder_args` と `build_from_rule_args` が重複（レベル:提案)
- **問題:** 2 つのメソッドがほぼ同一（`parse_from_path` → `load_from_env_file` → `new_radiko_client` → `new`）。
- **原則と「なぜ」:** 重複は「片方の変更をもう片方に適用し忘れる」原因。`RecorderArgs` と `RuleArgs` が両方 `ConfigArgs` を持つので、共通の組み立てに 1 本化できる。
- **修正例:**

  ```rust
  // 変更後: CLI 特有の args 型を踏まない共通コンストラクタに一本化
  pub async fn build_from_config_path(config_path: PathBuf) -> anyhow::Result<Self> {
      let radyko_config = RadykoConfig::parse_from_path(config_path)?;
      let radiko_credential = RadikoCredential::load_from_env_file();
      let radiko_client = new_radiko_client(radiko_credential).await?;
      Self::new(radyko_config, radiko_client).await
  }
  ```

  ```rust
  // cli / command 側の呼び出し
  // 変更前: AppState::build_from_recorder_args(args.clone())
  // 変更後: AppState::build_from_config_path(args.config.config_path.clone()).await
  ```

  「CLI の設定ファイルパスがどう取れるか」という知識を AppState から取り除くと、AppState が CLI（`cli::RecorderArgs`）に依存しなくなり、テストから直接 `PathBuf` で組み立てられるようになる。

### application/types.rs:16-22 と domain::station::Station — 「放送局」の型が多義的（レベル:推奨)
- **問題:** `application::types::Station`（`Nationwide` / `Id(String)` の enum）と、`domain::station::Station`（放送局 struct）と、`domain::program::StationId`（放送局 ID の newtype）が同名・類似で併存し、読者を混乱させる。
- **原則と「なぜ」:** 名前は「検索可能な識別子」であり、似た名前の複数型は間違えやすい。**検索の対象**（全国か局か）という概念はドメイン（検索のビジネスルール）に属するので、`application::types` に置かず domain へ移す。型の多義性は Rust Design Patterns の「[newtype イディオム](https://rust-unofficial.github.io/patterns/patterns/behavioural/newtype.html)」と、API Guidelines の **C-STRUCT（型を構造体/enum で表現）** が改善の指針です。
- **修正例（移す + 意味を名前に出す）:**

  ```rust
  // domain/search.rs に移動し、意味が伝わるようにリネーム
  /// 検索対象の放送局の指定。無指定（全国）か、特定の局 ID か。
  pub enum SearchStation {
      Nationwide,
      Id(StationId),   // 生の String でなくドメイン型 StationId を使えば型安全性が上がる
  }
  ```

  ```rust
  // application/types.rs から Station を削除し、domain::search::SearchStation を import
  use crate::domain::search::SearchStation;

  pub async fn search_programs(
      radiko_client: Arc<dyn RadikoClient>,
      keyword: Keyword,
      station: SearchStation,
  ) -> anyhow::Result<Programs> {
      match station {
          SearchStation::Id(station_id) => {
              radiko_client.search_programs(keyword.get(), Some(station_id.get().as_str())).await
          }
          SearchStation::Nationwide => radiko_client.search_programs(keyword.get(), None).await,
      }
  }
  ```

  ポイントは「同じ意味のものを違う名前で 3 回定義しない」。統一すれば、検索処理の分岐（`Nationwide` か `Id` か）が 1 箇所のヘルパーに集まり、`program_selector.rs` / `search_programs.rs` に散らばった重複も解消できる。

### application/credential.rs — シークレット保護が良い（肯定的）
- **肯定的:** メール/パスワードを `secrecy::SecretString` で保持し、`expose_secret()` を最小限の API（`expose_email_address` / `expose_password`）に閉じている。ログにも出す前に `format!("{env_file_path:#?}")` で経路だけにしてあり、トークンやパスワードをログしない配慮が良い。

---

## エラー処理・堅牢性

### src/application/utils.rs:8-14, 23-28 — `unwrap` / `expect` / `panic!` による失敗（レベル:推奨）
- **問題:** `now_in_tz_tokyo()` は `.map_err(|e| error!(...)).unwrap()`、`is_writable_output_dir` は `panic!` で失敗を握りつぶし、`tempfile_in(...).expect(...)`。
- **原則と「なぜ」:** `unwrap`/`panic` すると呼び出し元で回復できない。ただし固定タイムゾーンの変換は「壊れるとすれば自分のコードか環境」なので `expect` でも「この失敗は起き得ない」という意図を表せる。`expect` は Rust の**不正状態を即死させる設計**であり、メッセージに理由を書くのが慣習です（The Book の「[パニックするかしないか](https://doc.rust-lang.org/book/ch09-03-to-panic-or-not-to-panic.html)」）。`Result` を返す関数が `panic!` するのは、返り値の意味が壊れるので避けたい。
- **修正例:**

  ```rust
  // 変更前: map_err でログだけ出してから unwrap。ログは呼び出し側には届かない。
  // Zoned::now().datetime().in_tz(RADYKO_TZ_NAME)
  //     .map_err(|e| error!(...)).unwrap()

  // 変更後: 不変条件を expect で明示。失敗の情報（error レベルのログ + メッセージ）を残す。
  pub fn now_in_tz_tokyo() -> Zoned {
      Zoned::now()
          .datetime()
          .in_tz(RADYKO_TZ_NAME)
          .expect("Asia/Tokyo is a fixed zone and must always be convertible")
  }
  ```

  `expect` の文字列で「なぜ起きないと考えているか」を書くのがコツ。`.map_err(...).unwrap()` よりログと意図が同時に伝わる。

### src/application/utils.rs:23-28 — `is_writable_output_dir` が「判定」でなく副作用（レベル:提案)
- **問題:** 名前は `is_*`（判定）だが実際はディレクトリ作成＋一時ファイル作成＋`info!` という副作用。返り値は `()`。
- **原則と「なぜ」:** 「~かどうか」を返す名前に見える関数が `()` を返し副作用しかしないのは API として直感的でない。`ensure_writable_output_dir(&path) -> anyhow::Result<()>` のように名付け、`Result` を返すと使う側（`recorder.rs:21`）で失敗を明示的に扱える。
- **修正例（動作も含めて書き直し）:**

  ```rust
  // 変更前（recorder.rs:21）
  // Utils::is_writable_output_dir(&app_state.output_dir().to_string_lossy());

  // 変更後
  pub fn ensure_writable_output_dir(output_dir: &str) -> anyhow::Result<()> {
      // 存在しないなら作る。パスが不正ならここで失敗が返る
      std::fs::create_dir_all(output_dir)
          .with_context(|| format!("failed to create output dir: {output_dir}"))?;
      // 実ファイルを一時的に 1 つ作って「書けるか」を実際に試す → この tempfile は即削除される
      let probe = tempfile::tempfile_in(output_dir)
          .with_context(|| format!("output dir is not writable: {output_dir}"))?;
      drop(probe);
      info!("output_dir is writable");
      Ok(())
  }
  ```

  ```rust
  // 呼び出し側（command/recorder.rs:21, rule.rs:17）
  Utils::ensure_writable_output_dir(&app_state.output_dir().to_string_lossy())?;
  ```

  書き込み可否のチェックは「実ファイルを書いてみる」のが確実（パーミッションの実態を見る）。`is_` 命名をやめて `ensure_` にすると「作成も含む」副作用が API 名から伝わる。

### src/application/usecase/reserve_program.rs:114 — 録音ごとに `reqwest::Client::new()`（レベル:推奨)
- **問題:** `start_recording_for_live` が番組ごとに `reqwest::Client::new()` を生成する（`command/recorder.rs:90` の timefree も同様）。
- **原則と「なぜ」:** `reqwest::Client` は**接続プールと再接続**を持つ貴重なリソース。毎回 `new()` すると TCP/TLS の再接続とプールの再構築が起き、特に大量識局を扱うときに無駄。原則として 1 プロセスに 1 Client を共有すべき（`StreamHandler` も同じ Client を渡す設計にする）。reqwest は awesome-rust の Libraries > Network programming > HTTP にも掲載される標準的な選択で、公式ドキュメントでも Client 再利用を推奨しています（[reqwest::Client](https://docs.rs/reqwest/)）。パフォーマンス論点の負荷想定は [The Rust Performance Book](https://nnethercote.github.io/perf-book/) と併せて確認してください。
- **修正例（usecase のフィールドとして注入）:**

  ```rust
  pub struct ReserveProgramUseCase {
      radiko_client: Arc<dyn RadikoClient>,
      recorder_state: Arc<RecorderState>,
      http_client: reqwest::Client,   // ← 追加。アセンブリで 1 回だけ作る
  }

  impl ReserveProgramUseCase {
      pub fn new(
          radiko_client: Arc<dyn RadikoClient>,
          recorder_state: Arc<RecorderState>,
          http_client: reqwest::Client,   // コンストラクタに足す
      ) -> Self { ... }

      async fn start_recording_for_live(&self, program: Arc<Program>, ...) -> anyhow::Result<()> {
          // 変更前: let stream_handler = StreamHandler::new(reqwest::Client::new());
          let stream_handler = StreamHandler::new(self.http_client.clone());
          ...
      }
  }
  ```

  ```rust
  // 組み立て側（command/recorder.rs）
  // プロセスで 1 つの client を生成して全 usecase / handler で共有する
  let http_client = reqwest::Client::builder()
      .connect_timeout(std::time::Duration::from_secs(10))
      .timeout(std::time::Duration::from_secs(60))
      .build()?;
  let reserve_usecase = ReserveProgramUseCase::new(
      Arc::clone(&radiko_client), Arc::clone(&recorder_state), http_client.clone(),
  );
  let download_usecase = DownloadTimeFreeUseCase::new(http_client, ...);
  ```

  タイムアウトなどの接続設定も 1 箇所に集まるので、ネットワーク挙動の調整が楽になる。

### application/usecase/download_timefree.rs:76 — 各番組ダウンロード前に `refresh_auth`（レベル:提案)
- **問題:** プログラムごとに認証トークンを都度更新している。
- **原則と「なぜ」:** 安全側（トークン失効防止のため正当）だが、認証 API への追加往復が並列数分発生する。明示的な理由コメントがあると読み手に意図が伝わる。現在は正しいトレードオフなのでこのままでも良いが、コメントで「なぜ都度なのか」を残すと良い。
- **修正例（意図をコメントで固定）:**

  ```rust
  async move {
      info!("start download timefree {}", program.info());
      // タイムフリー音声 URL のセッションは短命であり、長時間のダウンロード中に
      // 失効する可能性がある。番組ごとに認証を刷新して、後続の URL 取得に
      // 有効なトークンを渡す意図（待ち合わせによるコスト増を許容）。
      shared_radiko_client.refresh_auth().await?;
      ...
  }
  ```

---

## アルゴリズム・ロジック

### application/audio_segments.rs:20-31 — reverse+pop のソート（レベル:提案)
- **問題:** `flush` は `sort_by_key(|a| Reverse(a.sequence))` で降順にし、`pop()` で末尾から取り出すことで昇順出力にしている。動くが意図が 1 ステップ読みにくい。
- **原則と「なぜ」:** 「昇順で並べたい」ならそのまま昇順ソート→イテレートが直球で、後の読者が迷わない。ただし `pop` はバイト列の移動が少ない、という観点で書いたのかもしれない。テストが動作を保証しているので必須ではないが、明快さなら昇順ソートが望ましい。
- **修正例（シンプルにし、テストで順序を保証）:**

  ```rust
  // 変更前: Reverse + pop（降順に並べて末尾から取る）
  // self.segments.sort_by_key(|a| Reverse(a.sequence));
  // while let Some(seg) = self.segments.pop() { writer.write_all(&seg.audio_bytes)?; }

  // 変更後: 昇順に並べてそのまま書く
  pub fn flush<W: std::io::Write>(mut self, writer: &mut W) -> anyhow::Result<()> {
      self.segments.sort_by_key(|a| a.sequence);   // 昇順
      for audio_segment in &self.segments {
          writer.write_all(&audio_segment.audio_bytes)?;
      }
      Ok(())
  }
  ```

  「降順→pop」も間違いではないが、「並べ替えの向き（昇順/降順）」という余計な変換を 1 ステップ入れることになる。`&self.segments` で参照のまま書けば所有権も不要。

### application/program_selector.rs:111-136 — `resolve` が station + selector の組み合わせをネスト match で処理（レベル:推奨)
- **問題:** `(Station::Nationwide | Station::Id) × (Selector::StartTimes | Selector::Keywords)` を 2 重 match で展開しており、`Station::Nationwide × StartTimes` は「非対応」警告して空を返す。同様の station 分岐が `search_programs.rs:16-23` と重複している。
- **原則と「なぜ」:** 「非対応」の組み合わせを実行時に `warn!` + 空で表現するのは、型で表せない（実行して初めてわかる）ため脆い。「組み合わせ爆発」は、対応しない組み合わせを**型の世界で存在させない**のが最善。「make illegal states unrepresentable（不正状態を型で表現しにくくする）」は Rust の型駆動設計の中心で、[Rust Design Patterns](https://rust-unofficial.github.io/patterns/) や The Book の「[enum とパターンマッチング](https://doc.rust-lang.org/book/ch06-01-defining-an-enum.html)」の応用です。
- **修正例（Select 相手を型で絞る）:**

  ```rust
  // 変更前: Selector が StartTimes | Keywords の両方を持てる
  // pub enum Selector { StartTimes(StartTimes), Keywords(Keywords) }
  // 実行時に match して「非対応」を warn で握りつぶす

  // 変更後: Keywords 用と StartTimes 用で別セレクタにする案
  pub struct KeywordSelector {
      station: Station,         // Nationwide | Id のどちらも可
      keywords: Keywords,
  }

  pub struct RuleSelector {
      station: StationId,       // 「指定した時刻から始まる放送を全国から録る」は非対応なので、
                                // Nationwide という状態そのものを型から外す
      start_times: StartTimes,
  }
  ```

  これで「全国 × 時刻指定」という**実行時まで存在する不正状態**がコンパイル時に消える。「実行時に警告して空を返す」はバグではなく仕様ならまだ良いが、型で消せるなら消す方が堅い。

---

## パフォーマンス

### application/config.rs:126-142 — clone の多用（レベル:提案)
- **問題:** `collect_program_selectors` で `self.keywords.clone()` / `self.rules.clone()`。
- **原則と「なぜ」:** 設定再読み込みのたびに呼ばれるので、量は小さいが「なぜ clone か」が不明確。`as_ref()` で参照にすれば、必要な場所だけ所有権を取れて明確になる（上の「設計・構造」セクションの修正例参照）。
- **補足:** 優先度が低いのは、`RecorderState` の録音処理に比べて本処理が毎回 `reload_config` 直後に 1 回呼ばれるだけで、パフォーマンス実害がほぼ無いため。**可読性のために直す**という位置づけ。

---

## テスト

### application/state.rs の `#[ignore = "radiko apiに依存"]`（肯定的 & 指摘）
- **肯定的:** 予約の追加/削除/重複排除といった**不変条件**（永続化とインメモリの一致、重複登録されない、削除できる）をテストしている。ローカル I/O だけで検証可能なものも多い。
 - **指摘（推奨）:** `get_reserved_program_test` は純粋ロジックのテストであり、radiko API には依存していないはず（リポジトリはローカルファイル）。`#[ignore]` を外して通常の `cargo test` で回すと、CI で検証対象が増える。「外部 I/O 依存テストは分離し、純粋ロジックはデフォルトで回す」というテスト戦略は The Book の「[テストの構成](https://doc.rust-lang.org/book/ch11-03-test-organization.html)」に沿います。テストランナーの高速化や並列実行に興味があれば awesome-rust で紹介される [cargo-nextest](https://nexte.st/) も選択肢です（発展課題）。
- **修正例（`#[ignore]` を外せる条件の評価）:**

  ```rust
  // get_reserved_program_test の場合
  // 依存しているのは tempfile とローカルファイル repository のみ → ignore を外せる
  #[tokio::test]
  // #[ignore = "radiko apiに依存"]   ← この行を削除
  async fn get_reserved_program_test() -> anyhow::Result<()> { ... }
  ```

  判断の目安は「テスト内で `radiko_client()` / `area_free_radiko_client()` / `.env` の認証情報に触れているか」。触れていなければデフォルトの `cargo test` で回して良い。AGENTS.md にある通り「radiko API に依存」は 23 テストが対象だが、その中に純粋ロジックが混ざっていないか見直す価値がある。

### application/search_programs.rs:33-63 — スモークテストの `assert!(...is_empty().not())`（レベル:提案)
- **問題:** `.not()` を使った二重否定で「空でないこと」を assert している。
- **原則と「なぜ」:** `assert!(!x.is_empty())` の方が読みやすい。ただしスモークテストとしての価値（API が生きているか・パースできるか）は十分にある。
- **修正例:**

  ```rust
  // 変更前
  assert!(search_programs(...).await?.to_vec().is_empty().not());
  // 変更後: 個数も含めて検証すると「API が応答した」だけでなく「想定通り何件か」も見る
  let programs = search_programs(...).await?;
  assert!(
      !programs.to_vec().is_empty(),
      "keyword search must return at least 1 program"
  );
  ```