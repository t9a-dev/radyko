# HLS 実装レビュー（src/application/hls.rs, 507 行・プロジェクト最大）

録音の心臓部。セグメント取得・ID3 除去・結合・サイズ検証までを担う。

> 参照: 本レビューの指摘は awesome-rust 由来のベストプラクティス（[docs/appendix/references.md](../docs/appendix/references.md)）に基づきます。HLS 仕様は IETF [RFC 8216](https://www.rfc-editor.org/rfc/rfc8216)、ID3 は [id3.org v2.4.0](https://id3.org/id3v2.4.0-structure)、並行性は tokio 公式ドキュメントを一次ソースとしています。

---

## 設計・構造

### src/application/hls.rs:404-431 — ID3 タグ解析が非常に正確（肯定的）
- **肯定的:** ヘッダサイズ 10 / フッタ 10、フラグ `0x10`（footer present）検出、ID3 サイズの syncsafe 整数解釈（`<<21 | <<14 | <<7 |`）が仕様（id3.org v2.4.0）に完全準拠している。`header_size`/`footer_size` を定数化してあるのも良い。先頭が `ID3` でないときは `warn!` して素通しする緩いフォールバックも「radiko の実データ」に対して現実的な判断。
- **教育補足（レベル:推奨）:** この関数は `.await` を一切含まないのに `async fn` になっている。`async fn` は呼び出し側にも `await` を強制するので、純粋関数なら `async` を外すとシンプル。これは clippy の [`unused_async`](https://rust-lang.github.io/rust-clippy/master/index.html#/unused_async) が検出する問題で、`async fn` は「本来 await 点があるもの」のための表現だという認識が大切です（The Book の「[async/await」](https://rust-lang.github.io/async-book/) を参照）。
- **修正例:**

  ```rust
  // 変更前: async fn skip_id3_tag_bytes(mut audio_segment: Bytes) -> anyhow::Result<Bytes>
  // 呼び出し側: Self::skip_id3_tag_bytes(packed_audio_segment).await.context(...)?

  // 変更後: await を含まないので普通の fn にする
  fn skip_id3_tag_bytes(mut audio_segment: Bytes) -> anyhow::Result<Bytes> {
      const ID3_HEADER_SIZE: usize = 10;
      const ID3_FOOTER_SIZE: usize = 10;
      // フッタ有無のフラグビット（ID3 v2.4 spec: bit 4）
      const ID3_FLAG_FOOTER: u8 = 0x10;

      if audio_segment.len() < ID3_HEADER_SIZE {
          bail!("too short for ID3 header");
      }
      if &audio_segment[0..3] != b"ID3" {
          warn!("ID3 header not found");
          return Ok(audio_segment);
      }

      let flags = audio_segment[5];
      // ID3 サイズは syncsafe 整数（各バイト 7bit 有効）。<<21/<<14/<<7 で正しく 28bit に組む。
      let size = (audio_segment[6] as u32) << 21
          | (audio_segment[7] as u32) << 14
          | (audio_segment[8] as u32) << 7
          | audio_segment[9] as u32;
      let mut total_size = ID3_HEADER_SIZE + size as usize;
      if flags & ID3_FLAG_FOOTER != 0 {
          total_size += ID3_FOOTER_SIZE;
      }

      audio_segment.advance(total_size);
      Ok(audio_segment)
  }
  ```

  定数を関数内 `const` にすることで「この値はこの関数の仕様」と局所化できる。呼び出し側の `.await` を外すのを忘れないこと（`collect_audio_segments` :211 と `handle_hls_stream_step` :387）。

### src/application/hls.rs:61-72, 221-264 — `ByteSize` / `verify_recorded_file`（レベル:推奨）
- **問題:** `BYTES_PER_SECS = 6164` という「1 秒あたりのバイト数」の**固定推定値**で録音サイズを検証している。CBR 前提のヒューリスティック。
- **原則と「なぜ」:** 音声ビットレートが一定という前提は radiko では大体成り立つが、仕様外の変動（メタデータ量、コーデック差）で誤判定し得る。検証は「下限を確保する」という**安全弁としての役割**としては正しい設計。ただ「この定数が実測に基づく」ことをコメントで示し、`:85-87` に測定根拠（2 時間 = 44381250 bytes）を残しているのは評価できる。
- **修正例（定数の根拠を型化 + 検証ロジックを少し簡潔に）:**

  ```rust
  // 変更前: const BYTES_PER_SECS: u64 = 6164; を検証関数の中で使い、括りを何度もしている
  impl StreamHandler {
      // 実測: 2時間(7200s)番組 = 44381250 bytes → 1s ≒ 6164 bytes の CBR 前提。
      // radiko のビットレート変更時はここだけ検証・直す。
      const BYTES_PER_SECS: u64 = 6164;
      // 検証の許容欠落は実セグメント約 1 本分（5 秒）に相当
      const TOLERANCE_SECS: u64 = 5;

      pub fn verify_recorded_file(
          byte_size: ByteSize,
          recording_duration: Duration,
      ) -> anyhow::Result<()> {
          let duration_secs = recording_duration.as_secs();
          if duration_secs <= Self::TOLERANCE_SECS {
              bail!("recording_duration must be greater than 5 seconds: {duration_secs}");
          }

          // 期待サイズ（下限）: 全長 ×bytes/秒 − 許容 5 秒分
          let expected_min_bytes = duration_secs
              .checked_mul(Self::BYTES_PER_SECS)
              .and_then(|b| b.checked_sub(Self::TOLERANCE_SECS * Self::BYTES_PER_SECS))
              .context("failed to calculate expected bytes")?;

          // 全番組を 5 秒以内の欠落で録れたか。下限が 0 なら「空ファイル以外全部 OK」になるので拒否。
          if expected_min_bytes == 0 {
              bail!("expected_lower_file_bytes is 0");
          }

          let actual_bytes = byte_size.as_bytes();
          if expected_min_bytes <= actual_bytes {
              return Ok(());
          }
          bail!(
              "recorded file too small. expected >= {expected_min_bytes}, actual: {actual_bytes}, duration_secs: {duration_secs}"
          );
      }
  }
  ```

  ポイントは「検証の数式が 1 つの式で読み切れる」こと。`checked_*` で数値オーバーフローに備える姿勢（panic しない優先）はコメント(:226)にちゃんと意図が残っていて良い。

### src/application/hls.rs:266-291 — `start_read` がスレッド/タスクを spawn してチャネルで返す（レベル:推奨）
- **問題:** 無限ループの HLS 読み取りを `tokio::spawn` し、`mpsc::channel` でセグメント（とエラー）を戻すデザイン。
- **原則と「なぜ」:** 「無限ストリームを bounded channel で流す Producer-Consumer」は正しい並行パターン。エラーもチャネル経由で伝播させ、Receiver 側で `audio_segment?` と拾える（:125）設計が良い。ただし **bounded channel の背圧（backpressure）**で `tx.send(...).await` がブロックすることを利用して Producer が追いつき過ぎない、という性質があることを分かって使っていると良い。この「背圧で速度差を吸収する」設計は tokio の [mpsc チャネル](https://docs.rs/tokio/latest/tokio/sync/mpsc/index.html) の典型的な活用法です。
- **修正例（コメントで意図を補完。実体の変更は不要）:**

  ```rust
  // mpsc::channel::<anyhow::Result<Bytes>>(6) の 6 の根拠をコメントに残す
  // radiko の HLS は常に 3 セグメントが載る。処理が遅れて buffer が 3 を超えても
  // 取りこぼさないようセグメント 2 回分（6）持たせた。
  // tx.send(...).await は buffer が一杯だとブロック(push back)されるため、
  // Producer が無尽蔵に先を読まず、録音側の消費速度に合わせられる。
  let (tx, rx) = mpsc::channel::<anyhow::Result<Bytes>>(6);
  ```

  背圧を理解していると、buffer サイズの調整（セグメント遅延 vs メモリ）を意図的に設計できる。これは並行プログラミングの「Producer/Consumer の速度差」という典型問題のよい実装例。

---

## エラー処理・堅牢性

### src/application/hls.rs:198-213, 374-384 — HTTP レスポンスの status を検証していない（レベル:推奨）
- **問題:** `segment_response.bytes()` を `status` の確認なしに使う（`collect_audio_segments` と `handle_hls_stream_step` の両方）。404/403/5xx のボディをそのまま音声として扱おうとする。
- **原則と「なぜ」:** `reqwest` はデフォルトで 4xx/5xx をエラーにしない。`.error_for_status()` を挟まないと「接続は成功してエラーページを取得」してもそれが検出されず、ID3 ヘッダなし→`warn` で素通し→ゴミデータをファイルに書き込む恐れがある。外部 HTTP の成功は常に明示的に検査すべき。reqwest の `error_for_status` は awesome-rust の Libraries > Network > HTTP に掲載される reqwest の公式 API で、HTTP 呼び出しの堅牢化の定番です（[reqwest::Response::error_for_status](https://docs.rs/reqwest/latest/reqwest/struct.Response.html)）。
- **修正例（2 箇所のうち collect_audio_segments 側。もう一方も同様）:**

  ```rust
  let media_playlist_response = self
      .inner
      .client
      .get(media_playlist_url)
      .send()
      .await
      .context("failed get playlist")?
      .error_for_status()                                  // ✨ status を検証
      .context("playlist request returned non-2xx status")?;
  let media_playlist_content = media_playlist_response
      .text()
      .await
      .context("failed to read playlist text")?;

  // セグメント側も同様に
  let segment_bytes = self
      .inner
      .client
      .get(segment_url.to_string())
      .send()
      .await
      .context("failed get segment")?
      .error_for_status()
      .context("segment request returned non-2xx status")?
      .bytes()
      .await
      .context("failed to read segment bytes")?;
  ```

  これで「セグメント取得失敗」が録音ループにエラーとして伝播して、`start_recording` の `remove_file`（:139）や時間差ダウンロードの `?` で正しく処理される。**エラーにするタイミングを「受信直後」に寄せる**のがポイント。

### src/application/hls.rs:137-141 — 録音失敗時にファイルを丸ごと削除（レベル:推奨）
- **問題:** `start_recording` で録音ループがエラー（含む最終 `verify_recorded_file` 失敗）なら `remove_file` して削除する。
- **原則と「なぜ」:** 検証に失敗した（=サイズ不足）ファイルを消すのは「不完全な録音を残さない」という意図として理解できる。しかし検証は「下限サイズに満たない」だけで、**途中まで録れた音声を救いたいケース**もある。消す/残すのポリシーは仕様判断なので、少なくとも削除の決定を「エラーと同義」にせず、ログで「どの程度録れたか」を残すと運用がしやすい。
- **修正例（「検証の失敗」と「I/O 失敗」で扱いを分ける案）:**

  ```rust
  // 変更前
  // if let Err(e) = recording().await {
  //     tokio::fs::remove_file(file_path).await?;   // どんなエラーでも削除
  //     return Err(e);
  // }

  // 変更後: 録音の「途中の異常」なら削除、最後の「サイズ検証」だけ外れるのは
  // 部分ファイルを残しつつ警告する、という運用判断をコードに落とす。
  let result = recording().await;
  match &result {
      Err(e) => {
          // サイズ検証の失敗は「録れたが小さすぎる」ことなので、壊れた破片として消したい
          error!("recording failed, removing partial file. error: {e:#?}");
          tokio::fs::remove_file(file_path).await?;
      }
      Ok(()) => {}
  }
  result
  ```

  重要なのは「この挙動を選んでいる理由」をコメントで残すこと。削除すると部分成果は失われる、というトレードオフを運用者が判断できるようにする。

### src/application/hls.rs:307, 322 — `allowable_excess_duration(5s)` とコメントの不一致（レベル:推奨）
- **問題:** `:317-318` のコメントに「10 秒までの segment を許容することにしている」とあるが、コードは `Duration::from_secs(5)` を 2 箇所（:187, :322）で指定している。
- **原則と「なぜ」:** コメントとコードが食い違うと、後でどちらが正か迷う。`TARGET_DURATION` が 5 秒なので「超過を 5 秒許容」=実質 10 秒まで、という意味なら、コメントを正確に直すか 2 箇所を共通定数化する。
- **修正例:**

  ```rust
  // ファイル冒頭付近（StreamHandler の定数として共通化）
  impl StreamHandler {
      /// hls_m3u8 のバリデータは TARGETDURATION を超えた segment を許容しない。
      /// radiko は TARGETDURATION=5s なので、追加で 5s の超過を認める
      /// （= 実質 segment 最大 10s までパース可）。
      const ALLOWABLE_EXCESS_DURATION: Duration = Duration::from_secs(5);

      // 2 箇所（:187, :322）
      // MediaPlaylist::builder().allowable_excess_duration(Self::ALLOWABLE_EXCESS_DURATION)
  }
  ```

  これで「5 秒の過剰が TARGETDURATION に対して『追加で』認められる」ことがコードとコメントで一致する。EC 2 箇所の `from_secs(5)` が 1 つの定数に集まる。

### src/application/hls.rs:417 — 未使用変数 `_version_bytes`（レベル:提案）
- **問題:** `let _version_bytes = 3..5;` は値が使われていない。
- **原則と「なぜ」:** コードの情報量を減らすため、不要なら削除、将来使うなら理由をコメントで残す。
- **修正例:** 削除する。もし「バージョンによって挙動を変える可能性」を残したいならコメントで明示する（現時点では不要なので削除で良い）。

---

## アルゴリズム・ロジック

### src/application/hls.rs:354-400 — 重複セグメント判定 `processing_sequence <= last_processed_sequence`（肯定的）
- **肯定的:** `#EXT-X-MEDIA-SEQUENCE + index` を基準に「一度処理したセグメントをスキップ」する設計が仕様（RFC8216）に基づき正しい。`:366` の `<=` で「同番号のみスキップ」ではなく「それ以前もスキップ」にしているのは再読込時の冗長を防いで良い。RFC 準拠の確認は [RFC 8216](https://www.rfc-editor.org/rfc/rfc8216)（Media Sequence の章）と、パースを担う `hls_m3u8` クレートの使い方（[docs.rs/hls_m3u8](https://docs.rs/hls_m3u8/)）で照合できます。
- **指摘（レベル:推奨）:** `last_processed_sequence` を `&mut usize` で渡してループで更新しているのは良いが、**ストリーム切替時**（`media_sequence` がリセットされる場合）の考慮がない。radiko では連番なので実害は低いが、堅牢にするには「ストリームの識別」とセットで考える。
- **修正例（リセット検知の案）:**

  ```rust
  // 処理開始時に「今回のメディアシーケンス」を記録し、
  // 新しい読み込みで media_sequence が大きく後退したらリセット扱いにする
  let current_sequence = media_playlist.media_sequence;
  if let Some(prev) = *last_processed_sequence_base {
      if current_sequence + segments_count < prev {
          warn!("media sequence reset detected: {current_sequence}");
          *last_processed_sequence = 0;   // 新しいストリームとして最初から取る
      }
  }
  ```

  実データで起きなければ「保険」レベルだが、**外部ストリームの前提は崩れうるもの**という意識を持つのが堅牢性の第一歩。

### src/application/hls.rs:48-54, 409-414 — `.await` しない `async fn` / 借用した一時値
- **問題:** `skip_id3_tag_bytes` は `async fn` だが await を含まない。`collect_audio_segments` の `Res` パターンなど、一時値の借用が散見。
- **原則と「なぜ」:** `async fn` はコンパイラに状態マシンを生成し、呼び出しに `await` を強制する。await を含まないなら通常 `fn` のほうがシンプル。`clippy::unused_async` が警告する類。ID3 除去は純関数なので `fn` にして `.await` を外すとよい（上の修正例参照）。

---

## パフォーマンス

### src/application/hls.rs:126-127 — セグメントごとに `file.flush()`（レベル:提案)
- **問題:** 受信セグメント（約 5 秒毎）ごとに `write_all` の都度 `flush` している。
- **原則と「なぜ」:** 5 秒毎の flush なら実用上は許容範囲。しかし flush を毎回やると syscall と OS キャッシュ反映が頻発する。`BufWriter` を挟むか、バッファをためて定期的に flush すると無駄が減る。録音の「途中でクラッシュしてもここまで保存」を重視するなら flush はむしろ正しい選択。
- **修正例（方針をコードに明示）:**

  ```rust
  while let Some(audio_segment) = audio_segments_receiver.recv().await {
      if end_recording <= Instant::now() {
          info!("end recording: {}", file_name);
          break;
      }
      let audio_segment = audio_segment?;
      file.write_all(&audio_segment).await?;
      // セグメント間隔は約 5 秒。緊急停止(crash)時に「ほぼ最新まで」
      // 保存されていることを優先して、受信のたびに flush している
      // （バッファリングで遅らせると最後の数秒が失われ得る）。
      file.flush().await?;
  }
  ```

  「なぜ毎回 flush するのか」をコメントで残すと、将来「パフォーマンス改善」で flush を減らす際にトレードオフを思い出せる。録音ツールでは「クラッシュ時の耐性」を優先するのは妥当。

### src/application/hls.rs:84-87 — 理論帯域の推定定数（肯定的 & 指摘）
- **肯定的:** 2 時間の実測値（`43,381,250 bytes`）から `6164 B/秒` を導き出しており、根拠が明確。