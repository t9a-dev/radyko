# 観点5: 決定論性・永続化フォーマット

> 一覧・総評・重要度サマリ: [README.md](README.md) | 各観点: [01 挙動](01-correctness-behavior.md), [02 並行](02-concurrency-ownership.md), [03 API](03-api-contract.md), [04 設計境界](04-design-boundaries.md), [05 決定論](05-determinism-persistence.md), [06 docs・テスト](06-naming-docs-tests.md), [学習ポイント](99-learning-points.md)

対象: `src/recording/state.rs:206–217`, `src/recording/repository.rs:36–57`

コミット `f310f63` の狙いは「録音予約情報管理ファイルへの書き出し順を放送開始日時でソートする」です。その狙いに対して、実装が達成しているのは半分です。ここは「バグ」ではなく「目的の定義が甘かった」という類の話で、Rust の `HashMap` と安定ソートの性質を知らないと気づけません。

---

## F5-1 【P2 / 確信度: 高】 `start_at` のみのソートは、同順（タイ）が残ったままです

### 現状（`state.rs:206–212`）

```rust
fn persist(&self) {
    let mut snapshot = self
        .reserved_programs          // ← HashMap<ProgramId, String>
        .iter()
        .map(|(id, info)| (id, info.as_str()))
        .collect::<Vec<_>>();
    snapshot.sort_by_key(|(program_id, _)| program_id.start_at().date());
```

### なぜ「決まらない」のか（Rust の仕組み 2 つ）

1. `HashMap` の反復順はプロセスごとに違います。`std::collections::HashMap` の既定 hasher `RandomState` はプロセス起動ごとにシードされるため、同じ内容でも `iter()` の順序が変わります。
2. `sort_by_key` は安定ソートです。比較で等しい要素は入力での並び順を保ちます。「安定」は決定的であることを意味しません。入力がランダムなら、タイの並びもランダムです。

`ProgramId` は `(StationId, StartAt, EndAt)` のタプル構造体（`program/program_id.rs:12–16`）なので、開始瞬時が同じで局が異なる要素は `start_at` では等値になります。radiko ではたとえば、22:00:00 開始の番組が複数局に存在します。したがってタイは現実的に発生します。

### 最小再現

「同一の sort key + 別 station」を 4 件 `HashMap` に入れ、`sort_by_key` をタイのまま通す、という最小再現です（`/tmp/hmorder.rs`。リポジトリには追加していません）。

```rust
use std::collections::HashMap;
fn main() {
    for run in 0..3 {
        let mut m: HashMap<(String, u64), ()> = HashMap::new();
        // 同じ開始瞬時（sort key）で放送局だけ違う、という想定
        for st in ["LFR", "TBS", "FBC", "QRR"] {
            m.insert((st.to_string(), 946684800_u64), ());
        }
        let mut v: Vec<_> = m.keys().map(|(s, _)| s.clone()).collect();
        v.sort_by_key(|_| 0); // start_at のみの sort（全て同値＝タイ）を再現
        println!("run {run}: {}", v.join(","));
    }
}
```

```console
$ ./hmorder        # 1 プロセス内で 3 回
run 0: LFR,QRR,FBC,TBS
run 1: LFR,TBS,QRR,FBC
run 2: LFR,TBS,QRR,FBC
$ ./hmorder        # プロセスを起動し直すと並びの起点が変わる
run 0: QRR,FBC,TBS,LFR
run 1: TBS,FBC,LFR,QRR
run 2: FBC,LFR,QRR,TBS
```

（同プロセス内で並びが固定に見えるのは、同じハッシュ表を使い回すからです。プロセスを起動し直すと変わるのが本質で、`reserved_programs` は常駐プロセス内で一度作られる＝そのプロセス中は固定、プロセスをまたいで毎回違う、という挙動になります。Docker で再起動のたびにファイルの行順が変わる、という形で観測されます。）

### 影響の範囲

- 正しさには影響しません。読み戻す `ProgramId::parse_from_string`（`program_id.rs:29–52`）は行順に依存しません。`collect_aired_program_ids` は `HashMap` を歩くので、書き出し順は取り出し順序にも影響しません。
- 実害が出るのは、人間が読む / 差分を比較する / いずれスナップショットテストにする、という用途です。`AGENTS.md` にある通り、この repo は config パースで `insta` スナップショットを使っているので、予約管理ファイルのテストを将来スナップショットにすると、この行順の揺れがそのまま flaky になります。
- コミットの目的（順序を決める）が達成できていない、というのがこの指摘の本体です。

### 修正の形（総順序にする）

(A) 比較関数で 2 段目・3 段目を足す（`program` モジュールを変えない最小形）

```rust
snapshot.sort_by(|(a, _), (b, _)| {
    a.start_at()
        .date()
        .cmp(&b.start_at().date())
        .then_with(|| a.station_id().get().cmp(b.station_id().get()))
        .then_with(|| a.end_at().date().cmp(&b.end_at().date()))
});
```

`sort_by_key` は使えません。`sort_by_key` のクロージャは `&T` の lifetimes を戻り値に載せられないため、`station_id().get()`（`&str`）をそのまま key にできず、`String` を毎回作ることになります（`sort_by` の方が clone が少ない、という話でもあります。ただしどちらも `Zoned` の clone が比較ごとに走るので、ファイル数百行では差は無視できるはずです。私は測っていません。数字で語る場所ではありません）。

(B) 比較を型に載せる（`ProgramId: Ord`）

資料 §9.2「独自メソッドより標準トレイトを実装する」の方向に沿うと、比較はここに置くのが本筋です。`Ord` があれば `snapshot.sort();` で終わり、余計なクローンも比較クロージャも不要です。

ただし注意が必要です。`#[derive(Ord)]` はフィールドの宣言順で比較します。`ProgramId(StationId, StartAt, EndAt)`（`program_id.rs:12–16`）に derive すると「局が先、開始時刻が後」の順序になり、コミットの意図（放送開始日時順）とズレます。意図どおりにするには手書きの `impl Ord` が必要です。

さらに、`StartAt` / `EndAt` は `PartialOrd` / `Ord` を derive していません（`program_id.rs:137–161`）。一方 `SeekStartAt` は derive しています（`program_id.rs:163` の `#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord)]`）。つまり同種の newtype で比較を許可した前例が既にあります。`StartAt` / `EndAt` に `Ord` を足すのは、この前例に沿った変更です（`jiff::Zoned: Ord` は jiff-0.2.38 `src/zoned.rs:3540` に実装を確認済み。JST 固定・夏時間なし（`RADYKO_TZ_NAME`）なので、瞬時比較と壁時計比較の結果は一致します）。

資料 §9.1 の方針（アプリでは必要になってから実装を追加する）に照らすと、「永続化の順序を決める」という必要が今出ているので、追加してよいタイミングです。

### 検証方法

`state.rs` のテストとして、同一 `start_at` / 別 station で 3 件登録し、予約ファイルの中身を直接読むテストを追加できます（既存テストと同じ `tempfile::NamedTempFile` パターン、`state.rs:311` 参照）。

```rust
// 変更例（説明用）
let content = fs::read_to_string(reserved_programs_file.path())?;
let order: Vec<String> = content
    .lines()
    .map(|line| line.split_ascii_whitespace().next().unwrap_or_default().to_string())
    .collect();
assert_eq!(order, ["FBC", "LFR", "TBS"]); // 開始同一 → station_id 順で決まる
```

今のコードでこのテストを書くと、失敗するか flaky になります（それがこの指摘の証拠でもあります）。逆に、直せば常に通るはずです。

---

## F5-2 【P3 / 確信度: 事実=高、効果は未測】 追加 0 件でも毎回フル書き込みします

`state.rs:187` は、`added_programs` が空であっても `self.persist()` を呼びます。今回追加された戻り値によって、「何も変わらなかった」ことが分かるようになりました。その情報を使っていない、という点だけです。

```rust
// 変更例（説明用）
if !added_programs.is_empty() {
    self.persist();
}
```

ただし「変更したほうが良い」とは強く言いません。今の挙動（毎 tick 無条件に書く）には、ファイルが外部で消されても 1 時間以内に復元されるという暗黙の自己修復があります（`command/recorder.rs:29–31` でパスを決め、`repository.rs:15–20` で `create_new` する作りの上では、意図しないが効いている性質です）。書き換え頻度は既定で 1 時間に 1 回（`src/config.rs:25`）なので、コストは計測するほどでもありません。「変えない」という選択も妥当で、その場合はこの性質をコメントか ADR に書いておくと、次に消した人が事故に気づけます。

---

## 確認済み・問題なし（フォーマットの往復について）

永続化フォーマットは `<station> <start> <end> <info>` の 1 行 1 件で、`parse_from_string` は 3 トークンを取り、残りを結合して info にします（`program_id.rs:41–44` の `line_iter.collect::<String>()` は区切りを復元しない）。info に空白が入ると往復で潰れます。

`Program::info()` は `sanitise_file_name::sanitise`（`program/program.rs:57–64`）を通しており、既定オプションは `normalise_whitespace: true` / `replace_with: Some('_')`（sanitise-file-name-1.0.0 `src/lib.rs:414–429` で確認）。ASCII 空白は `_` に置換されるので、現状のフォーマットは安全です。指摘にはしていません。（full-width space は `split_ascii_whitespace` の区切りにならないので、いずれ info に全角スペースが通る日が来ても、行の分割は壊れません。）

この観点で本当に必要なのは、「順序は読取側で再構築される」という事実です。つまり行順の決定論は人間と diff のために決める取り決めであり、そこを目的として書くなら総順序が必要だ、ということです。「決める」と決めたからには、中途半端に決めるといちばん読みにくい（一見決まっているようで、実は決まっていない）状態になります。
