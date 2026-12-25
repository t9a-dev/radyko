# 観点1: 意味・正しさ（挙動と仕様）

> 一覧・総評・重要度サマリ: [README.md](README.md) | 各観点: [01 挙動](01-correctness-behavior.md), [02 並行](02-concurrency-ownership.md), [03 API](03-api-contract.md), [04 設計境界](04-design-boundaries.md), [05 決定論](05-determinism-persistence.md), [06 docs・テスト](06-naming-docs-tests.md), [学習ポイント](99-learning-points.md)

対象: `src/recording/live.rs`, `src/recording/state.rs`, `src/command/recorder.rs`（`49409ef..fc1a187`）

この観点で最初に確認するのは、「重複予約の修正」が修正だけを連れてきていないことです。同じ変更で、失敗したライブ録音の再試行経路も塞がりました。それは不具合ではなく設計判断なので、判断として表に出すのが正しい扱い方です。

---

## F1-1 【要確認 / 影響: P2 相当 / 確信度: 挙動=高, 意図=不明】 失敗したライブ録音が、ライブ経路で二度と再試行されない

### 現状（コードで確認できる事実）

`RecorderActor::handle` の `Add` が「新しく追加できた番組だけ」を返します（`src/recording/state.rs:175–189`）。

```rust
RecorderCommand::Add(programs, sender) => {
    let added_programs: Vec<Program> = programs
        .into_iter()
        .flat_map(|program| {
            self.reserved_programs
                .insert(program.program_id(), program.info())
                .is_none()          // 既に存在した = None が返らない = 除外
                .then_some(program)
        })
        .collect();
```

`ReserveProgramActor::handle` はその返ってきた番組だけを録音予約として spawn します（`src/recording/live.rs:96–109`）。

一方、録音が失敗した場合、予約は消えません（`live.rs:191–196`、`RecordingEvent::Fail` 側はログのみ。このコメント自体が「ここでは録音予約情報を削除せず」を明示しています）。

2 つを合わせると、daemon loop（`command/recorder.rs:36–57`）の上で次の順序が確定します。

```text
tick N   : 番組 P を解決 → 予約 map に追加（永続化）→ 録音タスク spawn
           録音失敗 → Fail イベント → ログのみ（予約は残る）
tick N+1 : 番組 P を再び解決 → insert は Some(old) を返す → added_programs から除外
           → 録音タスクは spawn されない
```

同じ `ProgramId` に対して、ライブ録音は一度しか試みられません。`reserved_programs` は起動時にファイルから復元されます（`state.rs:155–160`）ので、プロセスを再起動しても同じです。

### なぜこれが論点か（変更前との差分）

変更前（`49409ef` の `live.rs:45–55`）は、解決された全番組に対して毎 tick spawn していました。この「毎 tick 再 spawn」が、まさに修正対象の重複バグそのものです。つまり

- バグの原因（毎 tick 再予約）と、
- 偶然の再試行機構（失敗しても次の tick でもう一度試みる）

は同じ 1 行でした。原因を断ったことで、偶然成り立っていた再試行まで一緒に断っています。

### 回収経路は本当にあるか（これは存在するので、意図なら正しい）

終了した番組は、タイムフリー側の経路が拾います。

- `timefree.rs:40–41` → `recorder_state.collect_aired_program_ids(None)`（`end_at < now` の予約を全取得）
- 成功時にのみ削除（`timefree.rs:69–79`:「失敗していたらそのまま残しておいて次回実行時に処理する」）

つまり現状の実際の契約は `ライブ録音 1 回 + 放送終了後のタイムフリー回収` です。これなら挙動として筋が通っています。ただし、

1. ライブ配信中に失敗した場合、同じ放送中にライブでリトライする経路は無い（放送開始後〜終了までの復旧機会がゼロ）
2. タイムフリーは radiko の 7 日窓に依存します。窓を過ぎた予約がどうなるか（ダウンロード失敗 → 削除されず残る → ファイルに行が増え続ける）は私は実行して確認していません（推測）
3. `timefree.rs:51–53` は 1 tick につき結果を 1 件しか処理していません（`download_results.next().await` を 1 回）。変更範囲外の観察ですが、「回収経路」を論じるなら併せて確認してください（実行はしていません）

### 変更例（いずれかを選ぶ。コードは変更していません）

(a) 意図どおりなら、契約として書く（いちばん小さい変更で、型も挙動も変わりません）

```rust
RecordingEvent::Fail(program_id) => {
    // ライブ録音の再試行はしない。予約は残し、放送終了後にタイムフリー経路で回収する。
    // （ライブ中の復旧機会を意図的に持たせない設計。変更するなら Add の応答に再試行情報を持たせる）
    info!("リアルタイム録音処理に失敗: {}", program_id);
}
```

さらに `docs/decisions.md` に ADR を 1 本（`docs/README.md` の Step 記述と ADR が対になっている運用に沿う形）。

(b) ライブ中の再試行が必要なら、区別を型に載せる

`Add` の応答を「追加できた/既存」の 2 値ではなく、`enum ReservationOutcome { New(Program), AlreadyReserved(ProgramId) }` の列にし、`AlreadyReserved` に対しては録音中フラグなどで二重 spawn を防ぐ、という方針です。ただし予約側に状態（running / failed）が増える分、コストも増えます。「失敗したら手動で消す」くらいの運用で足りるなら (a) で十分だと私は考えます。

### 検証方法

- 単体: 同一 `ProgramId` を 2 回送るケースは既存テスト `add_reserve_program_test`（`state.rs:394–399`）にありますが、これは `collect_aired_program_ids` の件数で「2 回目を登録しない」を間接に押さえるだけで、新しい戻り値（2 回目は空になる）自体は assert していません。戻り値の契約を直接押さえる行は追加されていないので、そこが抜ければ「spawn が 2 本立つ」バグは再発しても気付けません（観点6 F6-2）。
- 統合: `port::RadikoClient` を実装して `media_playlist_url_for_live` の呼び出し回数を数えるテストダブルを作り、同一番組で 1 回だけを期待する（`AGENTS.md`: 「No mocks exist … adding one is fine」なので追加自体は許容される方針です）。

---

## F1-2 【指摘なし（確認した）】 開始時刻を過ぎた番組に対する待機時間の扱いは安全

差分を読んでいて危なく見える場所なので、検証して問題なかったことを記録しておきます（「見つかったふり」をしないための項目）。

`reserve()` は開始時刻までの秒数で sleep します（`live.rs:116–125`）。`to_live_on_air_duration` は負になり得ます（`program.rs:125–134`）。

```rust
Duration::from_secs(
    self.program_id().start_at().clone().date()
        .duration_since(now)      // jiff: 戻り値は SignedDuration（符号付き）
        .as_secs()                // i64（負のままで返る）
        .try_into().unwrap_or(0_u64)   // 負値は 0 になる
        .saturating_sub(start_buffer.secs()),
)
```

`jiff-0.2.38` のソース（`src/signed_duration.rs:811–831`）を確認したところ、`SignedDuration::as_secs()` は `i64` で、負の符号を保ったまま返します（「The value returned is negative when the duration is negative」）。したがって `try_into().unwrap_or(0_u64)` で 0 に落ち、`saturating_sub` で下回りません。過去番組は「待機 0 秒で即録音開始」という従来どおりの挙動です。ここに今回の変更で入った不具合はありません。

（付随する設計判断として、「既に始まった/終わった番組を即座にフル尺でライブ録音する」は変更前から同じ挙動です。直すなら別の変更として扱うべきで、この差分の範囲外です。）

---

## F1-3 【P3】 `exec` の `Result` が表す範囲が読み取れない

`ReserveProgramUseCase::exec`（`live.rs:38–46`）は `anyhow::Result<()>` を返しますが、その成功は「解決して予約登録コマンドを渡した」までにしか及びません。録音自体の成否は `reserve()` 内部で log に流され、`()` として握りつぶされます（`live.rs:115`, `141–149`）。

daemon loop 側は `match reserve_program_usecase.exec(programs).await { Ok(_) => info!("recorder run success"), ... }`（`command/recorder.rs:81–84`）で「success」とログに出すので、失敗した録音があっても `recorder run success` が出ます。これは変更前と同じ挙動なので、直すなら別の変更です。ただし actor 化で「どの結果を待つのか」がさらに見えにくくなったので、`exec` の doc comment に待たされる範囲と待たされない範囲を 1 行書く価値があります（観点3 F3-1 と同じ論点）。

根拠: 追加の技術的観点（ガイドに直接の条項なし）。近い原則として資料 §7.6「`Option` / `Result` / `panic!` は API の契約に応じて使い分ける」があり、「失敗理由を呼び出し元が知る必要があるか」を先に決める、という話し方です。

---

## 確認済み・挙動に影響なし（参考メモ）

重複した `ProgramId` が送られたとき、`insert` は値（第 4 列の info 文字列）を上書きしますが、予約としての登録は最初に送られたものが残ります（`state.rs:181–184`）。つまり「決めるのは最初の人、値は最後の人」という混在です。現状は無害です。理由: 値は `reserved_programs` のファイル書き出し（`state.rs:206–217`）にしか使われず、読み戻した値を挙動に使う箇所がありません（`collect_aired` はキーのみ返す、`timefree` は ID のみ使用）。番組タイトルが radiko 側で後から変わる場合に最新の値が残り続ける、という意味で結果的に妥当です。指摘にはしません（ただ、この対称性の無さを意図して書いたのかは分かっておくと、後で値を使う日が来たときに判断できます）。
