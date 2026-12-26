# radyko(らでぃこ)

`radyko`はインターネットラジオサービスradikoの非公式ツール（番組録音・検索）です。HLS(HTTP Live Streaming)録音処理を実装しているため`FFmpeg`を必要としません。  
エリアフリープラン契約ユーザーの利用を想定しています。無料プランユーザーの利用も可能ですがテストを行っていません。radiko地域判定と定義したルールの齟齬により正常に動作しない可能性があります。

## 使い方

### 共通

- `git clone https://github.com/t9a-dev/radyko.git`
- `cd radyko`
- `sudo chmod +x ./init.sh && ./init.sh`実行後 `.env`ファイルの中身をradikoエリアフリーに登録しているメールアドレスとパスワードで置き換えます。エリアフリー未登録の場合は`RADIKO_AREA_FREE_*`の環境変数を削除してください。
- `docker run ghcr.io/t9a-dev/radyko:latest init > radyko.toml`で設定ファイルを初期化します。
  - `radyko.toml`を編集して録音したい番組のキーワードやスケジュール(cron)を指定します。

#### Docker Compose

- `docker compose up -d`実行で録音サーバーが立ち上がります。
- `docker compose logs recorder`実行でログを確認できます。

#### Docker

- `docker run -v $(pwd)/radyko.toml:/app/radyko.toml -v $(pwd)/recorded:/app/recorded --env-file .env ghcr.io/t9a-dev/radyko:latest recorder -c radyko.toml`で`radyko.toml`で定義されているルールに一致する番組を録音します。
  - `cron`式によるスケジュール又はキーワードによるルール定義に対応しています。
  - `docker run -v $(pwd)/radyko.toml:/app/radyko.toml ghcr.io/t9a-dev/radyko:latest rule -c radyko.toml`で設定ファイルの定義ルールに一致する番組一覧を表示します。
- `docker run ghcr.io/t9a-dev/radyko:latest search -k "オールナイトニッポン" -s "LFR"`でキーワード`オールナイトニッポン`、放送局ID`LFR`に一致する番組を検索して結果を表示します。

#### Cargo

`cargo run -- search -k "オールナイトニッポン" -s "LFR"`のように実行します。

##### build

`cargo build --release`でビルドを実行し、`target/release/radyko`を利用します。

## 開発メモ

### `ignore`属性テストについて

radikoのWeb APIに依存しているテストは基本的に`ignore`属性を付与しています。radikoのWeb APIは日本国外のIPアドレスをブロックします。GitHub Actionsのランナー上でradikoにアクセスするテストを実行すると必ず失敗するといったように環境に依存しているためです。  
`cargo test -- --include-ignored`で`ignore`属性を含めた全てのテストを実行できます。

### instaによるスナップショットテスト

[`insta`](https://insta.rs/docs/quickstart/)によるスナップショットテストを設定ファイルのパース処理テストで利用しています。設定ファイルのパース処理を変更した場合、`cargo insta review`によりスナップショット確認と更新を行います。

### コミット時の品質ゲート（prek）

[`prek`](https://prek.j178.dev/)で`pre-commit`フックを管理しており、ステージされたRustファイル（`*.rs`, `Cargo.toml`, `Cargo.lock`など）に対して以下を自動実行します。1つでも失敗するとコミットは中断されます。

| フック | 実行内容 |
| --- | --- |
| `cargo-fmt` | `cargo fmt --all`（自動整形してステージし直す） |
| `cargo-clippy` | `cargo clippy --all-targets --all-features --locked -- -D warnings` |
| `cargo-check` | `cargo check --all-targets --all-features --locked` |
| `cargo-build` | `cargo build --all-targets --all-features --locked` |
| `cargo-test` | `cargo test --all-features --locked` |

#### セットアップ

```sh
brew install prek   # または cargo install --locked prek
prek install        # Git フックを登録（リポジトリごとに1回）
```

Git 2.36以降の config ベースフック（`hook.prek-managed-pre-commit.*`）として登録されるため、`.git/hooks/`にファイルは作成されません。

#### 手動実行

```sh
prek run --all-files      # 全ファイルに対して実行
prek run cargo-clippy     # 特定フックのみ実行
prek run --last-commit    # 直前のコミット内容に対して実行
git commit --no-verify    # フックを一時的にスキップ（非推奨）
```

設定は[`prek.toml`](prek.toml)にあります。フックの追加・変更はこのファイルを編集してください。

## 注意事項

- 本ツールを利用して取得したコンテンツの著作権は各権利者に帰属します。録音データは私的利用の範囲内でのみ利用してください。  
- 本ツールの利用により発生したいかなる損害についても作者は責任を負いません。各自の責任において利用してください。  
- `radiko`は株式会社radikoの登録商標です。本ツールは非公式であり、同社とは一切関係ありません。

## ライセンス

本プロジェクトは、以下のいずれかのライセンスのもとで利用できます。

- MIT License（[LICENSE-MIT](LICENSE-MIT)）
- Apache License 2.0（[LICENSE-APACHE](LICENSE-APACHE)）

利用者は上記のいずれかを選択して適用できます。
