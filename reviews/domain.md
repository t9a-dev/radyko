# ドメイン層レビュー（src/domain）

対象: `domain/program/*`, `domain/station.rs`, `domain/region.rs`, `domain/logo.rs`, `domain/search.rs`

> 参照: 本レビューの指摘は awesome-rust 由来のベストプラクティス（[docs/appendix/references.md](../docs/appendix/references.md)）に基づきます。各「なぜ」には一次ソース（Rust API Guidelines / Rust Design Patterns / clippy / The Book 等）を名前で引用しています。行番号は本ブラッシュアップ時に実ソース（`cargo build` / `cargo test` グリーン、22 passed / 17 ignored）と再照合済みです。

---

## 設計・構造

### src/domain/program/duration_buffer.rs:3 — domain が application の config に依存している（レベル:必須）
- **問題:** `use crate::application::config::RecordingDurationBufferConfig;` と、`RecordingDurationBuffers::from_config` がアプリケーション層の型を受け取る。
- **原則と「なぜ」:** AGENTS.md のクリーンアーキテクチャでは「依存は内向き（domain が最内側。application は domain に依存して良いが、逆は不可）」が鉄則。domain が application に依存すると、domain 単体で再利用・テストできなくなり、変更が「外向き」に波及して循環依存の芽になる。`from_config` のような変換は、呼び出し側（application 層）で「ドメイン型 ← config」のマッピングとして行うのが正しい。これは [Rust Design Patterns（newtype と From/TryFrom）](https://rust-unofficial.github.io/patterns/patterns/behavioural/newtype.html) および Rust API Guidelines の **C-COMMON / C-CONVERSION（型変換は `From`/`TryFrom` に載せる）** に沿う実装です。
- **修正例（2ステップ。一括でやるとどこが変わったか分からなくなるので分割して進める）:**

  **Step 1: domain から変換ロジックを削除する**（`duration_buffer.rs`）

  ```rust
  // 変更前: domain が application::config に依存していた
  // use crate::application::config::RecordingDurationBufferConfig;
  // impl RecordingDurationBuffers {
  //     pub fn from_config(config: Option<RecordingDurationBufferConfig>) -> Self { ... }
  // }

  #[derive(Debug, Clone, Copy)]
  pub struct RecordingDurationBuffers {
      start_buffer: StartBuffer,
      end_buffer: EndBuffer,
  }

  impl RecordingDurationBuffers {
      pub fn new(start_buffer: StartBuffer, end_buffer: EndBuffer) -> Self {
          Self { start_buffer, end_buffer }
      }
      // from_config は消す。この型の責務は「開始/終了バッファを持つ」だけになる。
  }
  ```

  **Step 2: application 層にマッピングを置く**（`application/config.rs` の末尾など）

  ```rust
  use crate::domain::program::{EndBuffer, RecordingDurationBuffers, StartBuffer};

  // domain の StartBuffer/EndBuffer は std::time::Duration から作るので、config の u64 秒を変換
  impl From<Option<RecordingDurationBufferConfig>> for RecordingDurationBuffers {
      fn from(c: Option<RecordingDurationBufferConfig>) -> Self {
          match c {
              Some(c) => RecordingDurationBuffers::new(
                  StartBuffer::new(Duration::from_secs(c.start)),
                  EndBuffer::new(Duration::from_secs(c.end)),
              ),
              // config に buffer 指定が無いときのデフォルト（0 秒）は domain が持つ Default を使う
              None => Default::default(),
          }
      }
  }
  ```

  **呼び出し側（例: `state.rs:92-101` の `recording_duration_buffers`）はこう変わる**

  ```rust
  // 変更前: RecordingDurationBuffers::from_config(self.config.read()...duration_buffer_secs.clone())
  pub fn recording_duration_buffers(&self) -> RecordingDurationBuffers {
      let guard = self.config.read().expect("config RwLock poisoned");
      RecordingDurationBuffers::from(guard.recording.duration_buffer_secs.clone())
  }
  ```

  ポイントは 3 つ。(1) ドメインは「型から型」だけで config を知らない。(2) `From` 実装なので `::from_config(...)` と比べて汎用に使える。(3) `Default` のデフォルト値の責任が domain に残るのも自然。

### src/domain/program/program.rs:143, programs.rs:56 — domain が `RadikoClient` port に依存し、ネットワーク I/O を実行している（レベル:必須）
- **問題:** `Program::media_playlist_url_for_live(&self, radiko_client: Arc<dyn RadikoClient>)` や、`Programs::resolve_program_ids` / `resolve_selectors` / `start_time_to_programs` が、`crate::application::port::RadikoClient` を受け取って `.await` で外部 API を叩く。
- **原則と「なぜ」:** ドメイン層は**純粋なビジネスルール**（ここでは「番組」「時間計算」）のみを表現すべき。外部通信はユースケース（application 層）の責務。domain に I/O が入ると、(1) 単体テストにネットワークが必要になる、(2) 依存方向が破れる、の二重の害がある。port（trait）は application が定義し、**ポートの実装（アダプタ）だけが radiko を知る**のがクリーンアーキテクチャ（依存逆転の原則、DIP）。「トレイトをどこに置くか」の判断軸は The Book の「[トレイトで共通の振る舞いを定義する](https://doc.rust-lang.org/book/ch10-02-traits.html)」と、境界トレイトの設計は [Rust Design Patterns](https://rust-unofficial.github.io/patterns/) を参照してください。
- **修正例（`reserve_program.rs` の usecase へ移動）:**

  **Step 1: domain の `media_playlist_url_for_live` を削除**（`program.rs`）

  ```rust
  // 変更前: Program::media_playlist_url_for_live(&self, radiko_client: Arc<dyn RadikoClient>)
  // 変更後: このメソッドは domain に不要。Program はデータと時間計算の API だけを持つ。
  ```

  **Step 2: usecase 側で client を呼ぶ**（`application/usecase/reserve_program.rs` の `start_recording_for_live`）

  ```rust
  // 変更前
  let media_playlist_url = program
      .media_playlist_url_for_live(Arc::clone(&self.radiko_client))
      .await?;

  // 変更後: 「URL の取得」という外部 I/O は usecase の責務にして、
  // Program は「どの station か」という情報だけを提供する
  let media_playlist_url = self
      .radiko_client
      .media_playlist_url_for_live(program.station_id().clone())
      .await?;
  ```

  同様に `Programs::resolve_program_ids`（domain/program/programs.rs:35）のような「static っぽいのに client が要る」関数を domain に残すと、domain に `use crate::application::port::RadikoClient;` が残り続ける。これらは「複数 ID を解決して一覧を作る」ユースケースを `application/usecase/` に持つと domain が純粋なまま保てる。移行の目安は「**`await` が関数の中にある限り、それは domain の仕事ではない**」という指針。

### src/domain/program/program.rs:92-97 — ドメインメソッドが `sleep` という副作用を持つ（レベル:推奨）
- **問題:** `wait_for_live_on_air` が `tokio::time::sleep(Duration::from_secs(...))` を実行し、内部実装（`to_live_on_air_duration`）も含めて「待つ」という I/O / 時間消費を domain が担っている。
- **原則と「なぜ」:** ドメインは「開始まであと何秒か」を**値として返す**計算だけを行う。実際に眠ったり待ったりするのはユースケース。計算と実行を分離すると、時間計算を即座・決定的にテストでき、待機は application 層の制御フローに任せられる。
- **修正例（`reserve_program.rs` の spawn 処理との対応）:**

  **domain 側: 「待つべき秒数」を返す純粋関数に**

  ```rust
  // 変更前: このメソッドの中で sleep までしていた。`now: Option<Zoned>` の受け渡しも分かりにくい。
  // pub async fn wait_for_live_on_air(&self, start_buffer: &StartBuffer) { ... sleep(...) ... }

  // 変更後: 値を返すだけ。テストからは今の時刻を注入して即座に検証できる。
  pub fn seconds_until_live_on_air(&self, now: Zoned, start_buffer: &StartBuffer) -> u64 {
      self.program_id()
          .start_at()
          .date()
          .duration_since(&now)
          .as_secs()
          .saturating_sub(start_buffer.secs())
  }
  ```

  **usecase 側: 眠るのはこちら**

  ```rust
  // reserve_program.rs の spawn_reserve 内
  let wait_secs = program.seconds_until_live_on_air(Utils::now_in_tz_tokyo(), &buffer.start_buffer());
  tokio::time::sleep(Duration::from_secs(wait_secs)).await;
  ```

  副作用（sleep）を外に出すと、テストでは `seconds_until_live_on_air` に直接時刻を渡すだけで良い。`to_live_on_air_duration_test`（program.rs:203 のテスト）がすでにこの注入パターンで書かれているので、メソッドもそれに合わせると一貫する。

### src/domain/search.rs — `Filter` enum が未使用（レベル:推奨）
- **問題:** `domain::search::Filter` はどのコードからも参照されていない（grep で 0 件）。同様の `Filter` が `radiko/api/search.rs:48` に別定義であり、二重管理になっている。
- **原則と「なぜ」:** 未使用コードは読者の認知負荷を増やし、「どちらが本物か」を誤解させる。重複定義は「一つの事実を一箇所に」という DRY/単一情報源の原則違反。Rust では `dead_code` 警告（clippy / rustc）が未使用コードを教えてくれます。**「将来使うかも」で辞書を増やさず、使う段階で導入する**のが [Rust Design Patterns（YAGNI / unnecessary abstractions）](https://rust-unofficial.github.io/patterns/anti_patterns/)\* の流儀です（\* アンチパターン節はリンク先で確認）。
- **修正例（「domain が主」の方向で統一する場合）:** `Filter` は「過去/現在/全て」という**検索ドメインの概念**なので domain に置き、radiko アダプタはそれを config や DTO に変換するのが自然。

  ```rust
  // domain/search.rs（そのまま使う。Display + AsRefStr が既にある）
  #[derive(Debug, Clone, Copy, Display, AsRefStr, Deserialize)]
  pub enum Filter {
      #[strum(to_string = "future")]
      Live,
      #[strum(to_string = "")]
      All,
      #[strum(to_string = "past")]
      Timefree,
  }
  ```

  ```rust
  // radiko/api/search.rs: radiko 版 Filter を削除して domain 版を使う
  // 変更前: pub enum Filter { Live, All, Timefree }  ← 独立定義
  // 変更後:
  use crate::domain::search::Filter;  // export は domain/mod.rs に pub use search::Filter; を足す

  pub struct RadikoSearchCondition {
      pub key: Vec<String>,
      pub filter: Option<Filter>,   // 型が"どこに所属するか"が一目で分かる
      // ...
  }
  ```

  もし「radiko API に閉じた検索値」として本当に独立させたいなら、逆に `domain::search::Filter` を削除する選択肢もある。大事なのは**どちらか一方だけを残し、他方を消すこと**。両方残すのは将来の仕様変更で「直したつもりが他方が残っていた」事故の温床になる。

### src/domain/station.rs と src/domain/region.rs — ほぼ同一構造の `Station` と `RegionStation`（レベル:提案）
- **問題:** `Station`（station.rs）と `RegionStation`（region.rs）が `areafree: bool` vs `u8`、`id`/`name`/... とほとんど同じフィールド構成で二重定義され、mapper（`station_mapper.rs` / `region_mapper.rs`）でも変換が二重化している。
- **原則と「なぜ」:** 現状はまだ API レスポンス形状をそのまま写しただけの段階なので即直す必要はないが、実ビジネスで扱う「放送局」の概念を統一できるなら、domain に 1 種類の `Station` を持たせ、XML/JSON の違いはアダプタ側で吸収するのが単一情報源として良い。
- **修正例（方向性の提示）:** `RegionStation` の方が `area_id` と `region` 文脈（`RegionStations`）を持っているので、それを `Station` に統合するのが自然。

  ```rust
  // domain/station.rs に集約するイメージ
  pub struct Station {
      pub id: String,
      pub name: String,
      pub ascii_name: String,
      pub ruby: String,
      pub areafree: u8,      // XML 元の u8 を維持し、bool は利用側が == 1 で判定
      pub timefree: u8,
      pub logos: Vec<Logo>,
      pub tf_max_delay: u32,
      pub banner: String,
      pub area_id: Option<String>,     // region 応答のみに存在
      pub href: String,
      pub simul_max_delay: u32,
  }

  // mapper 側は「XML のどの応答をドメイン型に直すか」だけ残す
  impl From<StationXml> for Station { ... }
  impl From<RegionStationXml> for Station { ... }
  ```

  これで「放送局」の意味を 1 回だけ定義でき、将来フィールドが増えても domain の 1 箇所を直せばよい。逆に二重定義を続けるなら、`Station`（現在未使用）を消して `RegionStation` だけにする選択肢もある。**「将来使うかも」で辞書を増やさない**のがコツ。

---

## 可読性・命名

### src/domain/program/program.rs:169-191 — 大量のコメントアウトコード（レベル:推奨）
- **問題:** `mod program_id` の試作（`#[allow(dead_code)]` 付きの `deserialize` 関数、リダイレクトのコメント）が 20 行以上コメントアウトされたまま残っている。
- **原則と「なぜ」:** コメントアウトされたコードは「今は動いていない」ことが分かりにくく、後から見た人が「これは使えるの?」と迷う。バージョン管理（git）が履歴を保持するので、不要な実装は消してよい。意味のある文脈はコメントとして残す。
- **修正例:** `program.rs:169-191`（`// https://serde.rs/custom-date-format.html` から `// }` まで）を削除する。もし「カスタム deserializer の書き方」を記録しておきたいなら、コードブロックとしてではなく以下のような 1 行コメントに残す。

  ```rust
  // 注: ProgramId の StartAt/EndAt は jst_datetime モジュール（program_id.rs）で
  // "%Y%m%d%H%M%S" を Asia/Tokyo として独自 Deserialize している。
  // 参考: https://serde.rs/custom-date-format.html
  ```

### src/domain/program/program.rs:16-23 — `PartialEq` の手動実装（レベル:推奨）
- **問題:** `Program` の `PartialEq` を `ProgramId` 同士の一致で手動実装しており、`program_id`/`title`/`performer` 全体の等価性ではなく「ID 一致」を等価とみなしている。
- **原則と「なぜ」:** これは意図的で合理的（同じ番組は同 ID）だが、手動の `PartialEq` は「タイトルが違っても等しい」という直感に反する振る舞いを生む。`Eq` も実装されていない（`==` はできるが HashMap のキーにできない）。「ID による一致」を明示したいなら、`PartialEq` を実装せず名前付きメソッドにする方が意図が伝わる。Rust API Guidelines の **C-EQ（`PartialEq`/`Eq` は構造的な等価性を表し、名前付きメソッドと使い分ける）** がこの指摘の根拠です。
- **修正例（名前付き判定メソッドの案）:**

  ```rust
  // 変更前: 自動導出できず意味が曖昧な PartialEq
  // impl PartialEq for Program {
  //     fn eq(&self, other: &Self) -> bool { self.program_id() == other.program_id() }
  // }

  // 変更後: 等価演算子の意味を「全体一致」とし、同じ番組かは専用メソッドで
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Program { ... }

  impl Program {
      /// 放映枠の同一性（同じ放送局・開始・終了時刻）で比較する。
      pub fn same_air_slot(&self, other: &Self) -> bool {
          self.program_id == other.program_id
      }
  }
  ```

  こうすると `program == program2` は「全フィールド一致」、`program.same_air_slot(&program2)` は「同じ番組 ID」と、**等価性の意味が場所で変わらない**。重複予約チェック（`RecorderState::add_reserve_programs` は `HashSet<ProgramId>` なので PropertyId で一致判定済み）にも影響しない。

### src/domain/program/program.rs:56-62 — getter が毎回 `String` をクローンで返す（レベル:提案）
- **問題:** `title()` / `performer()` が `self.title.clone()` で `String` を返す。
- **原則と「なぜ」:** `&str` を返せば借用で済みクローン不要。`&self` の getter は通常 `&str` を返すのが慣習。Rust API Guidelines の **C-GETTER（getter は借用を返す）** に一致します（[docs/appendix/references.md](../docs/appendix/references.md) の §1 を参照）。
- **修正例:**

  ```rust
  // 変更前
  pub fn title(&self) -> String { self.title.clone() }

  // 変更後: 呼び出し側が必要なら .to_string() できる。所有権が要る場所だけ所有する。
  pub fn title(&self) -> &str { &self.title }
  ```

  注意: `info()` や `output_filename()` は `format!` で新しい String を作るので `&self.title` を渡せばよく、既存の呼び出し（`format!("{}", program.info())` 等）はこのまま動く。所有 String を要求するコールサイトがもし増えたら、`.to_owned()` をその場で呼ぶ。

---

## エラー処理・堅牢性

### src/domain/program/program.rs:64-72, 74-90 — `sanitise` でファイル名安全化（良い点）
- **肯定的:** `output_dir` / `output_filename` で `sanitise-file-name` により OS 非対応文字を除去している。外部由来（番組タイトル・パフォーマー名）をファイルパスに展開する際の「パストラバーサル / 不正ファイル名」対策として正しい。この防御は FUD ではなく必須の堅牢性。awesome-rust の Resources にある [Rust Security Handbook](https://github.com/yevh/rust-security-handbook) は、こうした「型安全性・パニック防止・入力検証」の考え方を体系的に学べます。
- **補足（レベル:提案）:** さらに堅くするなら `sanitise` の結果が空文字になるケース（タイトルが全て禁則文字）もあり、`output_dir` / `output_filename` が空パスを返さないようフォールバックを検討できる。極端なケースだが「ユーザー入力が空でパイプやカレントディレクトリを指す」事故は録音系ツールでは実際に起きる。

  ```rust
  pub fn output_filename(&self) -> String {
      let sanitised = sanitise(&format!(
          "{}_{}_{}_{}.aac",
          self.program_id().station_id().get(),
          self.program_id().start_at().date().strftime("%Y%m%d_%H%M%S"),
          self.title,
          self.performer,
      ));
      // sanitise が空（全部禁則文字）になった場合は識別子だけでも残す
      if sanitised.is_empty() { "unavailable_timestamp.aac".to_string() } else { sanitised }
  }
  ```

### src/domain/program/program_id.rs:176-180 — `checked_add` 失敗で `break`（レベル:提案）
- **問題:** `SeekStartAt::calculate_seek_start_times` で `checked_add(15.seconds())` の失敗時に `break` して静かに終える。
- **原則と「なぜ」:** 15 秒加算が失敗するのは日付が極端な場合だけで実質起きないため、`break` でも動作は正しい。ただし「失敗=終了」が暗黙なのは分かりにくい。Rust のエラー処理では「失敗時に何をするか」を必ず明示するのが基本（The Book の「[回復可能なエラーと `Result`](https://doc.rust-lang.org/book/ch09-02-recoverable-errors-with-result.html)」）。`anyhow::Context` の使い分けは [docs/appendix/references.md](../docs/appendix/references.md) の §3（エラー）を参照。
- **修正例（2 つの設計のうち好みで。どちらも「暗黙」でなくする）:**

  **案 A: エラーを返す（精密だけど呼び出し側の分岐が増える）**

  ```rust
  pub fn calculate_seek_start_times(start_at: StartAt, end_at: EndAt) -> anyhow::Result<Vec<Self>> {
      if end_at.date() <= start_at.date() {
          bail!("end must be greater than start");
      }
      let mut times = vec![];
      let mut current = start_at;
      while current.date() < end_at.date() {
          times.push(SeekStartAt(current.0.clone()));
          current = StartAt::new(
              current.date().checked_add(SEEK_STEP)
                  .context("failed add SEEK_STEP to seek start time")?,
          );
      }
      Ok(times)
  }
  ```

  **案 B: コメントで「終了条件」を明示（実用では十分）**

  ```rust
  while start_at.date() < end_at.date() {
      times.push(SeekStartAt(start_at.0.clone()));
      // 15 秒刻みの加算は現実的な日付範囲では溢れないが、溢れたら
      // これ以上リストが伸びないのでループ終了とする（== end 到達と同じ扱い）。
      let Ok(next_time) = start_at.date().checked_add(SEEK_STEP) else {
          break;
      };
      start_at = StartAt::new(next_time);
  }
  ```

  教育上のポイントは「**起きないことが分かっている失敗でも、'失敗時に何をするか'を明示する**」という習慣。`break` は「仕様として許容した」のか「たまたま動いてる」のか読者には区別できない。

### src/domain/program/program_id.rs:164-183 — マジックナンバー 15（radiko 仕様の前提）がコメントのみ（レベル:提案）
- **問題:** 15 秒刻みが HLS の「5 秒セグメント×3」という**外部仕様**に依存しているが、コード上は `15.seconds()` のベタ書き。コメント（:174-175）は丁寧。
- **原則と「なぜ」:** 外部仕様由来の定数は、その由来（URL/日付）を定数名・コメントで固定し、変更時に探せるようにすると保守性が上がる。
- **修正例:**

  ```rust
  use jiff::{Span, ToSpan};

  impl SeekStartAt {
      // セグメント 5 秒 × 3 = 15 秒。radiko の HLS は medialist に 15 秒分が載る仕様。
      // https://www.rfc-editor.org/rfc/rfc8216 が基点。仕様変更時はここだけ直す。
      const SEEK_STEP: Span = 15.seconds();

      pub fn calculate_seek_start_times(mut start_at: StartAt, end_at: EndAt) -> Vec<Self> {
          if end_at.date() <= start_at.date() {
              error!("end must be greater than start");
              return vec![];
          }
          let mut times = vec![];
          while start_at.date() < end_at.date() {
              times.push(SeekStartAt(start_at.0.clone()));
              let Ok(next_time) = start_at.date().checked_add(Self::SEEK_STEP) else {
                  break;
              };
              start_at = StartAt::new(next_time);
          }
          times
      }
  }
  ```

  定数にすると (1) `15` が複数回出てこない、(2) 変更時にこの 1 箇所を直せば全部に反映される、(3) テストで `SEEK_STEP` を参照して仕様を固定できる。

---

## テスト

### src/domain/program/program.rs 他 — タイムゾーン込みの時間テストが丁寧（良い点）
- **肯定的:** `parse_datetime_in_tz_tokyo` で JST 前提の境界ケース（バッファ直前 30 秒、放送直前猶予 1 分、日付またぎ）を検証している。`to_live_on_air_duration_test` のように「今何時か」を注入できる設計（`Some(now)` を受け取る）はテスト容易性が高く良い。

### src/domain/program/program_id.rs:165-183 — `calculate_seek_start_times` のテストが sort に依存（レベル:推奨）
- **問題:** テスト `calculate_seek_start_times_test` で結果を `.sort()` してから順序固定のインデックスアクセスしている。
- **原則と「なぜ」:** 実装は既に昇順で返すのに、テストがソートに頼っているのは「順序という仕様」を検証し損ねる。関数が返す**順序**も契約なら、ソートせずそのままの順序を検証すべき。ソートしてしまうと「不定順でも OK である」と誤って暗黙宣言することになる。境界ケース（逆転範囲など）を手で列挙する代わりに、awesome-rust のテスト関連で紹介される [proptest](https://proptest-rs.github.io/proptest/) を使えば「任意の範囲で『昇順かつ終了時刻未満』が守られる」ような**プロパティ**も検証できる（発展課題）。人為的なソートはその邪魔をします。
- **修正例（順序も仕様として検証し、境界ケースも足す）:**

  ```rust
  #[test]
  fn calculate_seek_start_times_returns_ascending_order() {
      let start = parse_datetime_in_tz_tokyo("2000-01-01 00:00:00");
      let end = parse_datetime_in_tz_tokyo("2000-01-01 00:01:00");
      let times = SeekStartAt::calculate_seek_start_times(StartAt::new(start), EndAt::new(end));

      // 順序の契約を検証するためにソートしない
      let expected = ["20000101000000", "20000101000015", "20000101000030", "20000101000045"];
      let actual = times.iter().map(|t| t.display().to_string()).collect::<Vec<_>>();
      assert_eq!(actual, expected);   // Vec 同士の比較でインデックスアクセスも不要
  }

  #[test]
  fn calculate_seek_start_times_with_reversed_range_returns_empty() {
      let end = parse_datetime_in_tz_tokyo("2000-01-01 00:00:00");
      let start = parse_datetime_in_tz_tokyo("2000-01-01 00:01:00");
      let times = SeekStartAt::calculate_seek_start_times(StartAt::new(start), EndAt::new(end));
      assert!(times.is_empty());      // 現在は error! ログ→空。この挙動も契約として固定
  }
  ```

  「ソートしない」ことに抵抗があるなら、「実装が昇順を保証する」ことを変更しようとしているのか、それとも仕様か、をチームで決めてコメントに残すと良い。