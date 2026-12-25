# 付録 B: 横断的な設計メモ

本編 §4 の Step から参照する、特定の Step に紐づかない設計観点です。
「なぜその配置・その境界にするか」を判断するときに開いてください。

---

## 1. 型の置き場所（値オブジェクト・エンティティ・DTO）

### 1.1 原則

1. 値オブジェクトは「所属する概念」と一緒に置く。`ProgramId` は `program/`、
   `ByteSize` は `media/`。不変条件と挙動は、関係する概念と同じ変更理由を持ちます。
2. 「値オブジェクト専用モジュール」は作らない。`value_objects.rs` / `domain/vo/` は
   「実装技法」で切った箱で、概念を表しません。偽の凝集・ゴミ箱化・変更単位の不一致を招きます。
3. 横断的に共有するプリミティブだけ、概念名モジュールへ。radyko の `media/` は
   「メディア処理という概念」のモジュールで、`ByteSize`（値）と `verify`（判定）は変更理由が別なので
   `byte_size.rs` / `verify.rs` に分けます（1 ファイル = 1 概念）。
4. 値オブジェクトと DTO を区別する。不変条件を持つものが値オブジェクト、フィールドを写すだけの
   運搬用コンテナは DTO です。radyko の `region.rs` / `station.rs` / `logo.rs` は radiko XML の写しで、
   性質は DTO です（`domain` にあるから値オブジェクトだというわけではありません）。

### 1.2 公開面と物理配置を分ける（Rust 2018 方式）

`foo.rs` に `mod` 宣言と `pub use` を置き、実体を兄弟 `foo/` に置きます。
呼び出し側は `crate::program::ProgramId` のように平坦に書け、物理配置の変更が公開面を壊しません。

```rust
// src/program.rs — 公開面を集約（実体は兄弟 program/ に置く）
mod duration_buffer;
mod program_id;
mod programs;

pub use duration_buffer::{BufferSecs, EndBuffer, RecordingDurationBuffers, StartBuffer};
pub use program_id::{EndAt, ProgramId, RadykoDateTime, SeekStartAt, StartAt, StationId};
pub use program::Program;
pub use programs::Programs;
```

> マイクロソフトの [tgrep](https://github.com/microsoft/tgrep) は、大規模プロジェクトながら
> `mod.rs` を使わずにこの方式で運用しています。`mod.rs` も動作しますが、本編 Step 3-B で `foo.rs` 方式へ統一します。

### 1.3 チェックリスト

1. この値はどの概念を支えるか → その概念のモジュールへ。
2. 2 つ以上の概念が共有するか → そのときだけ概念名モジュールへ（値オブジェクト専用箱は作らない）。
3. 挙動・不変条件を持つか、運搬用 DTO か。
4. コンストラクタで不正値を防げるか（フィールドは private、検証は `new`）。
5. 依存の向きが内向きか（中心のモジュールが CLI や具象アダプタの型を知らないか）。
6. 公開面を平坦にし、定義場所を呼び出し側から隠したか。

---

## 2. 境界づけられたコンテキスト（モジュールをどこで閉じるか）

「何を module にするか」ではなく「**どの変更を一緒に閉じ込めるか**」で境界を見つけ、Rust の
module / 可視性 / crate で強制します。

- Bounded Context = crate という機械的な対応はしません。まず module + 可視性、必要になったら crate へ昇格します。
- 「技術レイヤで切る」から「変更理由で切る」へ移すと、radyko では
  `recording` / `discovery` / `radiko` / `program` / `media` になります（本編 Step 3）。
- crate への昇格条件は「相互依存をコンパイラに物理的に禁止させたい」「独立配布・再利用がある」など、
  説明できる制約があるときです（本編 Step 6）。学習目的で切る場合は本編 Step 6-B を参照
  （crate 境界で守れること・守れないことを確認できる）。

### 2.1 境界 trait（port）の置き場所

radyko の `RadikoClient` / `ReservedProgramRepository` は外部 I/O と中心ロジックの境目に置く trait です。
本編 §3.5 の要点を、付録では判断の背景として補足します。

- consumer side に定義する（依存逆転）。中心ロジックが必要とする操作を trait として宣言し、
  アダプタ（`radiko/`）が実装します。定義をアダプタ側に置くと、中心ロジックが具象実装に依存します。
- 「何を差し替えるのか」「誰がその操作を必要とするのか」を言えないなら trait にしない。
  具象型・関数・クロージャで足りる場合との比較を必ず行います。
- テストのためだけに trait を作らない。radyko は `#[ignore]` と純粋ロジックの分離で、
  オフライン検証をすでにできる状態にあります。
- trait は 2 つで足りる。外部 API と永続化だけを境界にし、それ以外は具象で扱います。

> 良い実例が `radiko/` 自身です（本編 Step 3-B 後は `radiko.rs` が公開面）。`radiko.rs`（旧 `radiko/mod.rs`）は
> `new_radiko_client` の 1 関数だけを公開し、`api` / `dto` / `mapper` を非公開にして、アダプタの内部を外へ漏らしていません。

---

## 3. シリアライズ / デシリアライズ（境界とのやりとり）

- シリアライズは境界の仕事。ワイヤ形式の型は `radiko/dto`（XML / JSON）に置き、
  `radiko/mapper` でドメイン型へ変換します。永続化形式は `recording/repository.rs` が所有します。
- ドメインの型には「不変条件」だけを持たせます。radyko の `ProgramId` などに付いた `Deserialize` は
  既存の負債で、新しくは広げません。
- 表示（ユーザー向け文字列）と永続化形式を混ぜない。`ProgramId` の `Display` はファイル行の形式、
  `Program::info()` は表示用、と用途で分かれています。

### 判断のコツ

- 型を動かす前に `derive` の実使用を `grep` で確かめる（呼ばれているからあるのか、後で要るかも、のデッド derive か）。
- 「同じ意味の型が 2 つある」（開始点の `domain::StationId` と `application::types::Station`）ときは、
  意味が同じなら統合し、文脈が違うなら 2 つのまま残す、と説明できるようにする。

---

## 4. 状態の排他制御

- ロックは「守るべき同時アクセスがあるとき」にだけ足します。
- `AppState::config` の `Arc<RwLock<RadykoConfig>>` は、ループごとに再読込があり読み手が多いため
  ロックが妥当です。
- `RecorderState` の `Arc<RwLock<HashMap<ProgramId, String>>>` では、現行コードで同時書き込みが起こり得ます。
  書き込みが 2 つの別タスクに分かれているためです。
  - `ReserveProgramUseCase::spawn_recording_event_handler` が spawn したタスク（録音完了時に `delete_reserved_program`）
  - `command/recorder.rs` のループから呼ばれる `DownloadTimeFreeUseCase`（タイムフリー完了時に `delete_reserved_program`）
- したがって「書き込み経路を 1 本（`&mut self`）にすれば `RwLock` は不要」という方針は、経路を 1 本に統合した後に
  成り立つ話です。統合しないまま `Arc<RwLock>` を外すと、`read → modify → write` の間に別タスクが割込み、
  データ競合ではなく**更新の取りこぼし**が起きます。まず経路を数えること。
- 起点は上記の判断軸（「同時アクセスがあるかを先に測る」）です。その先に、
  actor 化（状態を所有する 1 タスク + コマンド channel）で `Mutex` すら不要にできる選択肢があります。
  `RecorderState` は本編 Step 8 で actor 化し（書き込みが競合するため）、
  `AppState::config` は読み手多数のため `RwLock` のまま併存させます。具体的な手順は
  [専用のリファクタリングガイド](design-notes-actor.md)（= 本編 Step 8 の詳説）を参照してください。
- `std::sync::Mutex` と `tokio::sync::Mutex` の使い分けは「`await` をまたぐか」。
- 同じ軸はアダプタ内部にも向けます。`RadikoAuth`（`Arc<RwLock<RadikoAuth>>`）も書き込み経路が 2 本以上あり、
  さらに 1 回の操作で read guard を取り直すため世代が混ざります（ロックを強化しても直らない）。
  本編 Step 9 で扱います。詳説は [付録 B-3](design-notes-b3.md)。
  ただし Step 9 は actor 化にはなりませんでした（actor を試して測った結果、形が変わった。B-3 §4.1）。
- 逆に、所有する状態を持たないデータの流れ（タイムフリー ダウンロードの各段）は actor 化しません。
  `Stream` + `buffer_unordered` が Rust の非同期パイプラインです（B-3 §2）。
- 排他と配信の道具は役割で分けます。コマンドは `mpsc`、依頼と応答は `oneshot`、最新値の共有は `watch`。
  `RecorderState`（逐次的に変わるコレクション）はコマンド channel が合い、
  `RadikoAuth`（まるごと置き換わる不変値）は `watch` + 単一フライトが合いました。
  読み取りを `watch` に移すと `await` をまたぐロック自体が不要になります（Step 9 / B-3 §4.2）。
- I/O の本数は別の軸です。誰が値を所有するか（この節）と、同時に何本外へ出るか（予算）は混ぜません。
  後者は本編 Step 10 / [付録 B-4](design-notes-b4.md) で扱います。

---

## 5. 計算量・表現（補足）

- `clone()` を減らすこと自体を目的にしない。削減できる割り当てと、増えるライフタイム制約を比較します。
- `T` / `&T` / `&mut T`、`String` / `&str`、`Vec<T>` / `&[T]` を、その用途で選びます。
- `Iterator` / `match` / `let else` は読みやすさで選び、短さを正解にしない。
