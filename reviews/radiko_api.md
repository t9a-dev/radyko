# radiko API アダプタ層レビュー（src/radiko）

対象: `api/*`（auth, stream, program, search, station, endpoint, utils）, `client.rs`, `dto/*`（xml, json）, `mapper/*`

> 参照: 本レビューの指摘は awesome-rust 由来のベストプラクティス（[docs/appendix/references.md](../docs/appendix/references.md)）に基づきます。行番号は実ソース（build/test グリーン）と再照合済みです。

---

## エラー処理・堅牢性

### src/radiko/api/auth.rs:91 — 外部 API 応答のパース失敗で `panic!`（レベル:必須）
- **問題:** エリア ID を正規表現で抜き、マッチしない場合 `panic!("failed get area_id. ...")`。
- **原則と「なぜ」:** radiko の HTML は仕様変更/地域外/一時障害でフォーマットが変わり得る。`panic!` するとプロセスが握りつぶせず即死し、連続録音中の全タスクが落ちる。外部 I/O の失敗は「ありえる」ので `Result` にして呼び出し元（`RadikoAuth::init` の呼び出しチェーン）に伝播すべき。`.unwrap()`/`panic!` は「自身が保証する不変条件」にのみ使う（The Book の「[パニックするかしないか](https://doc.rust-lang.org/book/ch09-03-to-panic-or-not-to-panic.html)」）。この「外部入力をパニックにしない」考えは awesome-rust で紹介される [Rust Security Handbook](https://github.com/yevh/rust-security-handbook)（型安全性・パニック防止）とも一致します。
- **修正例:**

  ```rust
  // 変更前
  let Some(area_id_caps) = area_id_pattern.captures(&response_body) else {
      panic!("failed get area_id. not found pattern area_id");
  };
  let default_area_id = area_id_caps[0].to_string();

  // 変更後: パターン不整合をエラーとして返す。レスポンスの先頭 200 バイトを出すと原因調査に役立つ
  let default_area_id = area_id_pattern
      .find(&response_body)
      .map(|m| m.as_str().to_string())
      .ok_or_else(|| {
          anyhow!(
              "failed to parse area_id from {}. body head: {:?}",
              Endpoint::area_id_endpoint(),
              &response_body[..response_body.len().min(200)]
          )
      })?;
  ```

  正規表現 `[A-Z]{2}[0-9]{2}` は `{2}` が繰り返し量指定子でキャプチャグループを持たないため、`captures()[0]`（=グループ0=マッチ全体）と `.find()` は完全に同義。`captures()` + `get(1)` のような「グループを取り出す」書き方はグループが無いのに誤ってそこを指すため不適切。`.find()` が意図を素直に表す。`format!` でレスポンス断片を出すのはログの場所を特定するためで、機密（パスワード等）が出ないように冒頭だけに絞るのがコツ。

### src/radiko/api/auth.rs:117-133 — 応答ヘッダを `.unwrap()` で取得（レベル:必須）
- **問題:** `res_auth1.headers().get("X-Radiko-Authtoken").unwrap().to_str()?` の 3 箇所（Authtoken/KeyOffset/KeyLength）。サーバーがヘッダを返さなかったら panic。
- **原則と「なぜ」:** `HeaderMap::get` は `Option`。radiko が仕様変更でヘッダを削る/改名するとアプリが落ちる。`.context(...)` で「どの API のどのヘッダが欠けたか」をエラーメッセージに残して `?` で伝播させると、デバッグもしくはエラー処理ができるようになる。`unwrap` を `?` + `Context` に置き換えるのは anyhow の見本で、stdlib の瞬間に使うのが定石（[anyhow 公式ドキュメント](https://docs.rs/anyhow/)）です。
- **修正例（ヘルパーを切り出して 3 箇所を統一）:**

  ```rust
  /// auth1 レスポンスから必須ヘッダを取り出し、欠けてたら分かりやすいエラーを返す。
  fn required_header<'a>(headers: &'a reqwest::header::HeaderMap, name: &str) -> anyhow::Result<&'a str> {
      headers
          .get(name)
          .and_then(|v| v.to_str().ok())
          .with_context(|| format!("auth1 response missing/invalid header: {name}"))
  }

  // 呼び出し側
  let auth_token = required_header(res_auth1.headers(), "X-Radiko-Authtoken")?;
  let offset: usize = required_header(res_auth1.headers(), "X-Radiko-KeyOffset")?.parse()?;
  let length: usize = required_header(res_auth1.headers(), "X-Radiko-KeyLength")?.parse()?;
  ```

  補足: `auth_key[offset..offset + length]`（:134）は index アクセスで、`offset/len` が `auth_key` の長さを超えると panic。こちらも `get(...)`/`checked` 系を使うと安全（整数値であることも検証済みなのでエラーで返す）。

### src/radiko/api/auth.rs:110-114 — auth1 レスポンスの status 未検証（レベル:推奨）
- **問題:** auth1 は `.send().await?` だけで status を確認せず、その後ヘッダにアクセスする。auth2 は `is_success()` を確認している（:147）のに auth1 はしていない。片方だけ status 検証があるのは不整合。
- **原則と「なぜ」:** HTTP は成功判定を明示すべき。`error_for_status()` を一貫して使うと、失敗時に早期に明確なエラーが出る。
- **修正例:**

  ```rust
  let res_auth1 = logined_client
      .get(auth1_url)
      .headers(headers)
      .send()
      .await?
      .error_for_status()
      .context("auth1 request failed")?;
  ```

  auth2 は `status().is_success()` で返しているので auth1 と揃える（`error_for_status()` にするか、どちらも同じ流儀に）。**同じ認証フローの 2 段階でエラー処理方式が違う**のは、後任が「片方にだけ直しを入れる」事故を生む。

### src/radiko/api/stream.rs:46, 139 — MasterPlaylist パース失敗を `bail!`（レベル:推奨）
- **問題:** `let Ok(master_playlist) = MasterPlaylist::try_from(...) else { bail!(...) }` で、パース失敗を `bail` している。
- **原則と「なぜ」:** 意味は正しい（パース失敗をエラー化）が、`anyhow::Context` を使えばより簡潔に同じ意図を書ける。`bail` は「早期終了時」に、パース+文脈付加は `?` で、と使い分けると読みやすい。
- **修正例:** ただし元の `bail!` はエラーにパース対象のコンテンツ本文を載せているので、文脈には内容を必ず含める（壊れた m3u8 を残すと原因調査ができる）。

  ```rust
  // 変更前
  let Ok(master_playlist) = MasterPlaylist::try_from(content) else {
      bail!("master_playlist_content: {:#?}", master_playlist_content)
  };

  // 変更後: パース失敗に「どの内容か」を文脈として足す
  let master_playlist = MasterPlaylist::try_from(content)
      .with_context(|| format!("failed to parse master playlist as hls_m3u8. content: {content}"))?;
  ```

  なお`:43-45` のように `let master_playlist_content: &str = &self.get_...await?;` と一時値を参照で受けるのは寿命が紛らわしい。直接 `let master_playlist = MasterPlaylist::try_from(&self.get_...().await?)?` のように 1 変数に収める方がスコープが明確。

### src/radiko/api/auth.rs:212-224 — 公開認証キーのフォールバック（肯定的）
- **肯定的:** `get_public_auth_key` がスクレイプ失敗時にハードコード済みの既知キーへフォールバックするのは、「月例で変わる公開鍵」に対する実運用上の優しい対応。`:220` のコメントで出典（playerCommon.js）を明示しているのも良い。

---

## 設計・構造

### src/radiko/api/stream.rs:39-64 と 115-156 — medialist URL 取得の重複（レベル:推奨）
- **問題:** `get_medialist_url_for_live` と `get_medialist_url_for_timefree` が「MasterPlaylist を取得→パース→`variant_streams.first()` の `ExtXStreamInf.uri` を取り出す」という同一処理をほぼ複写している。
- **原則と「なぜ」:** DRY（重複は変更時の見落としの温床）。抽出処理を共通ヘルパーに寄せると、パース改善を 1 箇所で反映できる。
- **修正例:**

  ```rust
  /// MasterPlaylist 文字列から先頭の variant stream URI を取り出す。
  fn extract_variant_stream_uri(content: &str) -> anyhow::Result<String> {
      let master_playlist = MasterPlaylist::try_from(content)
          .context("failed to parse master playlist")?;
      master_playlist
          .variant_streams
          .first()
          .and_then(|variant| match variant {
              hls_m3u8::tags::VariantStream::ExtXStreamInf { uri, .. } => Some(uri),
              _ => None,
          })
          .map(|uri| uri.to_string())
          .with_context(|| format!("no ExtXStreamInf in master playlist. head:\n{content:#?}"))
  }

  // live 側と timefree 側はどちらも次の形に写経していた処理をこれで置き換え
  let media_playlist_url = extract_variant_stream_uri(&master_playlist_content)?;
  ```

  これで「URI の取り出しロジック」を 1 箇所で直せ、`variant_streams.first()` の扱いを変更しても漏れがない。

### src/radiko/api/auth.rs:76-173 — 認証初期化の副次副作用（レベル:推奨）
- **問題:** `RadikoAuth::init` が「エリア取得→ログイン→auth1→auth2」を全部順に実行する。責務は 1 つだが手続きが長く、部分失敗の回復が難しい。
- **原則と「なぜ」:** 教育上の着眼点としては、`init` を小さなステップ関数に分割し、各ステップが `Result` を返す設計にすると、デバッグと「どの段階で失敗したか」の報告が明確になる。
- **修正例（分割＋失敗段階を型で表す）:**

  ```rust
  impl RadikoAuth {
      pub async fn init(credential: Option<RadikoCredential>) -> Result<Self> {
          let area_id = Self::resolve_area_id().await?;
          let cookie = Self::login(&credential).await?;          // Option なら空 Jar
          let logined = Self::build_logined_client(cookie.clone())?;
          let (token, offset, length) = Self::auth1(logined).await?;
          let authed_client = Self::auth2(cookie, token, &auth_key, offset, length).await?;
          Ok(Self {
              inner: Arc::new(RadikoAuthRef {
                  area_id, ...
              }),
          })
      }

      // 各ステップの責務と失敗箇所がメソッド名+エラーで分かる
      async fn resolve_area_id() -> Result<String> { ... }
      async fn auth1(client: Client) -> anyhow::Result<(String, usize, usize)> { ... }
  }
  ```

  `auth1` が成功したのに `auth2` が失敗した場合、「ヘッダは取れたが partial key が不正」なのか「HTTP が 401」なのかが自分のトレースログで分かるようになる。分割自体は任意だが、**失敗経路を目で追える**ことが価値。

### src/radiko/api/endpoint.rs:123-180 — 時間フォーマットが 2 通り（free と area-free で不整合）（レベル:推奨）
- **問題:** `timefree_playlist_create_url_endpoint` は `program_id.clone().start_at().format(...)`（`RadykoDateTime::format`）を使う一方、`timefree_for_area_free_...` は `program_id.start_at().clone().date().strftime(...).to_string()` を使う。同じフォーマットを 2 通りの方法で実現しており、片方を直したらもう片方を直し忘れる危険。
- **原則と「なぜ」:** 同一の変換は同じ経路を通すべき（単一情報源）。パラメータ受取も `Timefree` 側は `ProgramId` の所有、free 側は `&ProgramId` と不統一（`:124` vs `:147`）。
- **修正例（両者を「format + &ProgramId」に統一）:**

  ```rust
  // 共通ヘルパー: ProgramId を URL クエリ用の datetime 文字列に直す
  fn program_time_params(program_id: &ProgramId, seek_start_at: &SeekStartAt) -> (String, String, String) {
      (
          program_id.start_at().format("%Y%m%d%H%M%S"),
          program_id.end_at().format("%Y%m%d%H%M%S"),
          seek_start_at.format("%Y%m%d%H%M%S"),
      )
  }

  pub fn timefree_playlist_create_url_endpoint(
      program_id: &ProgramId,          // ← & に揃える（所有権は呼び出し側にある）
      seek_start_at: &SeekStartAt,
      lsid: &str,
  ) -> String {
      let (start_at, end_at, seek) = program_time_params(program_id, seek_start_at);
      format!(
          "https://tf-f-rpaa-radiko.smartstream.ne.jp/tf/playlist.m3u8?station_id={}&start_at={}&ft={}&end_at={}&to={}&seek={}&preroll=0&l=15&lsid={}&type=b",
          program_id.station_id().get(), start_at, start_at, end_at, end_at, seek, lsid
      )
  }
  ```

  `RadykoDateTime::format`（`jiff` の strftime）に統一すればフォーマット文字列の扱いが 1 つになる。呼び出し側（`stream.rs:timefree_stream_url`）も `&program_id` を渡す形に変わる。

### src/radiko/client.rs:162-193 — new → init → init_inner → build_inner の 4 段の無意味な間接（レベル:提案)
- **問題:** `new→init→init_inner→build_inner` と 4 層に分かれており、`init_inner` は `build_inner` をそのまま呼ぶだけ（await もない）。
- **原則と「なぜ」:** 間接が多すぎると追いにくい。無駄な層は学ぶ上でもノイズになる。
- **修正例:**

  ```rust
  // 変更前: new → init(await) → init_inner(await) → build_inner(純)
  // 変更後: new → init の 2 段に圧縮
  impl RadikoClient {
      pub async fn init(credential: Option<RadikoCredential>) -> anyhow::Result<Self> {
          let auth_state = Arc::new(tokio::sync::RwLock::new(RadikoAuth::new(credential).await?));
          let client = Client::new();
          let inner = RadikoClientRef {
              stream: RadikoStream::new(Arc::clone(&auth_state)),
              program: RadikoProgram::new(client.clone()),
              search: RadikoSearch::new(client),
          };
          Ok(Self { auth_state, inner: Arc::new(inner) })
      }
  }
  ```

  実際に `.await` する唯一の箇所は `RadikoAuth::new` なので、`async fn` は `init` 1 つで足りる。**layering の原则は「必要だから」**であって、「ためらいで層を足す」のは逆効果。

### src/radiko/api/mod.rs:5-6 と api/station.rs — `RadikoStation` が `#[allow(dead_code)]`（レベル:推奨）
- **問題:** `RadikoStation`（`stations_from_area_id` / `stations_all`）は本番コードからは未使用で、テスト専用になっている。
- **原則と「なぜ」:** 不要なら削除するか、将来使うなら「なぜ保留しているか」をコメントで残す。`#[allow(dead_code)]` は「意図的に未使用」の合図だが、それが本当に意図か後任に伝わらない。dead_code はコンパイラの警告が教えてくれますが、`#[allow]` で抑止するより「理由コメント + 削除 or 意図明示」が健全です（[Rust Design Patterns / clippy](https://rust-lang.github.io/rust-clippy/master/index.html)）。
- **修正例（2 つの選択肢）:**

  ```rust
  // 選択肢 A: 消す（git に履歴が残る）
  // mod station;  を api/mod.rs から削除、station.rs と関連 mapper を削除

  // 選択肢 B: 意図をコメントで明示して残す（「検索機能で利用予定」等）
  // 将来の「番組表の地域別一覧」表示に使う予定。それまで #[allow(dead_code)] で保留。
  #[allow(dead_code)]
  pub(in crate::radiko) mod station;
  ```

  テストスモークにも使われているので、消すならテストの整理も含めて考える。「保留する理由」が書いてあれば、後任は「いつ使うの?」と迷わない。

### src/radiko/api/search.rs:48-56 と domain/search.rs — `Filter` の二重定義（レベル:推奨）
- **問題:** `radiko/api/search.rs` の `Filter` と `domain::search::Filter` が同じ enum（`future`/``/`past`）で二重定義されている。domain 側は未使用。
- **原則と「なぜ」:** 同一概念の 2 定義。どちらか一方に統一し、他を消す（詳しくは domain.md の修正例を参照）。
- **修正例（radiko 側を domain に寄せる）:**

  ```rust
  // domain/search.rs — 統合先として Serialize を追加（現状 Deserialize/Display/AsRefStr/Copy のみ）
  #[derive(Debug, Clone, Copy, Serialize, Deserialize, Display, AsRefStr)]
  pub enum Filter {
      #[strum(to_string = "future")]
      Live,
      #[strum(to_string = "")]
      All,
      #[strum(to_string = "past")]
      Timefree,
  }

  // radiko/api/search.rs
  // 変更前: 独自定義だった Filter。削除する。
  // 変更後:
  use crate::domain::search::Filter;   // domain に公開を足す

  #[derive(Debug, Clone, Serialize, Deserialize)]
  pub struct RadikoSearchCondition {
      pub key: Vec<String>,
      pub filter: Option<Filter>,      // 型の所在が「ドメイン概念」であることが分かる
      // ...
  }
  ```

  注意: `RadikoSearchCondition` は `#[derive(Serialize)]` のため、domain 側 `Filter` に **`Serialize` を追加**しないとコンパイルできない。追加分は radiko 独自定義から引き継ぐ。一方「radiko API の URL クエリ値」はアダプタ内の翻訳として `impl From<Filter> for &'static str`（`"future"` 等）を `radiko` 側に置く、という役割分担にすると、パースと表示（`Display`）の責務も整理しやすい。

---

## 可読性・命名・スタイル

### src/radiko/client.rs:79-93 — `now_on_air_programs` の冗長な collect
- **問題:** `.to_vec().into_iter().collect::<Vec<_>>()` と往復のクローンをしている。`.into_iter().collect::<Vec<_>>()` は `to_vec()` をそのまま複製するだけで無価値。
- **原則と「なぜ」:** 無意味なイテレートは可読性を落とすだけ。
- **修正例:** ただし `RadikoProgram::now_on_air_programs` は `anyhow::Result<Programs>`（`Vec<Program>` ではない）を返し、実装している trait `now_on_air_programs` は `anyhow::Result<Vec<Program>>`（`port/radiko_client.rs:22`）を要求する。`Programs` をそのまま返すと**シグネチャが合わず、呼び出し側 `hls.rs` の `.first()` も壊れる**。`to_vec()` で `Vec<Program>` にする必要があるので、`collect` の往復だけを省く。

  ```rust
  // 変更前
  Ok(self.inner.program.now_on_air_programs(&area_id).await?.to_vec().into_iter().collect::<Vec<_>>())
  // 変更後: to_vec() で Vec<Program> にし、無意味な collect の往復だけを省く
  Ok(self.inner.program.now_on_air_programs(&area_id).await?.to_vec())
  ```

  もし仮に `now_on_air_programs` が `Result<Vec<Program>>` だったなら `Ok(...)` の wrap も不要になるが、この実装は `Result<Programs>` なので `to_vec()` が必要。

### src/radiko/client.rs:116, 127-129 — `let _ = condition.filter.insert(...)` の使用（レベル:推奨）
- **問題:** `let _ = condition.filter.insert(Filter::Timefree);` のように Option の `insert` の返り値（前回値）を捨てている。
- **原則と「なぜ」:** `Option::insert` は「古い値を返す」API。値をセットしたいだけなら `=` で代入するのが自然で、`insert` は読者に「古い値に関心があるの?」と誤解させる。
- **修正例:**

  ```rust
  // 変更前
  let _ = condition.filter.insert(Filter::Timefree);
  // ...
  let _ = condition.start_day.insert(start_day.strftime(start_day_format).to_string());

  // 変更後: 代入。前回値を確認したい場面だけ insert を使う
  condition.filter = Some(Filter::Timefree);
  condition.start_day = Some(start_day.strftime(start_day_format).to_string());
  ```

### src/radiko/api/utils.rs:8-27 — `generate_md5_hash`（レベル:推奨/提案）
- **問題:** (1) `Zoned::now().in_tz("UTC").unwrap()` で panic の可能性（固定 UTC なので実質起きないが）。 (2) `hex::encode(result).to_string()` は `hex::encode` が既に String を返すので `.to_string()` は冗長。 (3) 実は `.millisecond()` しか時刻を使っていない（0-999 のミリ秒）ので、乱数のみで一意性を担保している。
- **原則と「なぜ」:** 「lsid っぽいランダム値」なので一意性要件は緩い。必要な情報量（ランダム性）に合わせた簡潔な実装が良い。
- **修正例:**

  ```rust
  pub fn generate_md5_hash() -> String {
      // lsid は「一意に見えれば良い」だけの目印。乱数 + 時刻(ミリ秒)を混ぜて十分なランダム性を出す
      let random_num: u32 = rand::rng().random_range(0..1_000_000_000);
      let timestamp = Zoned::now()
          .in_tz("UTC")
          .expect("UTC is always a valid fixed zone")
          .millisecond();
      let input = format!("{random_num}{timestamp}");
      hex::encode(Md5::digest(input.as_bytes()))   // hex::encode は String を返す
  }
  ```

  `expect` で「固定ゾーン」を宣言し、`.to_string()` の冗長を省くと、なぜこの実装なのかが 3 行で分かる。

### src/radiko/api/endpoint.rs:42-77 — `#[allow(dead_code)]` の多数のエンドポイント関数（レベル:推奨）
- **問題:** `station_list_from_area_id_endpoint` / `station_list_all_endpoint` / `date_programs_endpoint` / `stream_url_list_endpoint` が未使用。
- **原則と「なぜ」:** 未使用コードは整理候補。ただしテスト（:215, :232 等）で URL 生成の妥当性を検証している価値はあり、エンドポイント一覧としてドキュメント的役割もある。「仕様メモとして残したい」ならその旨をコメント化すると良い。
- **修正例:** このモジュールに「全エンドポイントはテストで URL を固定検証している」というコメントを冒頭に置く。

  ```rust
  // radiko の全エンドポイントをここに集約する。URL が変わるたびにここだけ直し、
  // 各 test_* が生成 URL を文字列比較で固定している。
  ```

---

## セキュリティ

### src/radiko/api/auth.rs:96-149 — ログイン情報のフォーム送信（肯定的）
- **肯定的:** メール/パスワードを `login_info`（HashMap）でまとめて `.form()` 送信し、ログには出していない。`SecretString` 由来で取得しているのも一貫している。`:148` の auth2 エラー時に status テキストのみを返し、認証情報は含んでいない。

### src/radiko/api/endpoint.rs — パスにユーザー入力をそのまま連結（レベル:提案)
- **問題:** `weekly_programs_endpoint(station_id)` などが `format!(".../{}.xml", station_id)` とユーザー入力（設定由来）を URL パスに直接埋め込む。
- **原則と「なぜ」:** `station_id` は設定ファイルや CLI 由来なので信頼度は高いが、`/` や `..` を含むと意図しない URL になる。URL 構築は struct 化するか、正当な値の検証を入れると堅牢。入力を検証してから使う「外側で検証・内側は検証済みだけ受ける」方針は [Rust Security Handbook](https://github.com/yevh/rust-security-handbook) の入力検証章と、型駆動設計（[Rust Design Patterns の newtype イディオム](https://rust-unofficial.github.io/patterns/patterns/behavioural/newtype.html)）で学べます。
- **修正例（軽量なバリデーション）:**

  ```rust
  /// 放送局 ID は英数字中心の短い識別子。URL に埋め込む前に形式を検証する。
  /// 不正なら None を返し、呼び出し側は検証エラーにする。
  fn valid_station_id(station_id: &str) -> Option<String> {
      let ok = !station_id.is_empty()
          && station_id.len() <= 16
          && station_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
      ok.then(|| station_id.to_string())
  }

  pub fn weekly_programs_endpoint(station_id: &str) -> anyhow::Result<String> {
      let station_id = valid_station_id(station_id)
          .ok_or_else(|| anyhow!("invalid station_id: {station_id:?}"))?;
      Ok(format!(
          "{}program/v3/weekly/{}.xml",
          API_URL,
          station_id
      ))
  }
  ```

  注: `.expect(...)` で検証済みを宣言する形だと不正入力で panic が残り、本レビューが auth.rs:91 で指摘した「外部入力で panic させない」方針と矛盾する。ここでは `Result` を返して呼び出し側に伝播させる（任意の呼び出し側は `?` / `context` で受ける）。「呼び出し側でバリデーションし、URL 組み立ては検証済みの値だけ受け付ける」と、調査対象が絞り込める。

---

## テスト

### tests / mapper — パース・マッピングの適切な分離（肯定的）
- **肯定的:** `mapper/` が DTO→domain の変換を `From`/`TryFrom` で担い、DTO（`dto/*`）と domain（`domain/*`）を分離している。XML/JSON 双方に `TryFrom<...> for Program` を実装する形は、入力を型で閉じて安全に変換する良い設計。

### src/radiko/mapper/program_mapper.rs:51-124 — XML と JSON の `ft`/`to` パース重複（レベル:推奨）
- **問題:** `TryFrom<ProgramXml>` と `TryFrom<ProgramJson>` で、日時文字列→`Zoned` のパース+エラー整形がほぼ同一で二重化。
- **原則と「なぜ」:** フォーマット文字列だけ違う同一処理。共通ヘルパーに寄せると、エラーメッセージ整形も 1 箇所で直せる。
- **修正例:**

  ```rust
  // mapper モジュール内の共通ヘルパー
  fn parse_jst(s: &str, field: &str, format: &'static str) -> Result<Zoned, ProgramParseError> {
      let civil = DateTime::strptime(format, s).map_err(|e| {
          ProgramParseError::Invalid(format!("failed parse {field}: {s}, error: {e:#?}"))
      })?;
      civil.in_tz(RADYKO_TZ_NAME).map_err(|e| {
          ProgramParseError::Invalid(format!(
              "failed convert {field} to Zoned({RADYKO_TZ_NAME}): {s}, error: {e:#?}"
          ))
      })
  }

  // XML 側
  impl TryFrom<ProgramXml> for Program {
      type Error = ProgramParseError;
      fn try_from(value: ProgramXml) -> Result<Self, Self::Error> {
          const FMT: &str = "%Y%m%d%H%M%S";
          let ft = parse_jst(&value.ft, "ft", FMT)?;
          let to = parse_jst(&value.to, "to", FMT)?;
          Ok(Program::new(
              ProgramId::new(StationId::new(value.station_id), StartAt::new(ft), EndAt::new(to)),
              value.title.clone(),
              value.pfm.unwrap_or_default(),
          ))
      }
  }

  // JSON 側は FMT = "%Y-%m-%d %H:%M:%S" で同じ形になる
  ```

  エラーメッセージの言い回しが 2 箇所で微妙に違う（`failed parse ft` 等）のも、ヘルパーに集めれば必ず揃う。**パースのフォーマット文字列だけは JSON/XML で異なってよい**が、処理の流れは共通化できる。`parse_jst` に単位まで含めるなら、`StartAt`/`EndAt` を返す形にさらに進められる（ここでは入門編として日時オブジェクトまで）。