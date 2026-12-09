# 開発者ガイド

[English](../en/DEVELOPER_GUIDE.md) · [简体中文](../zh-CN/DEVELOPER_GUIDE.md) · 日本語

リポジトリの各部分がどうつながっているか、それぞれの部分でどう作業するか、どうリリースするかを説明します。テストのコマンドと CI が実行する内容はすべて[テスト](TESTING.md)にあります。

## 構成

| フォルダー | 内容 |
| --- | --- |
| `crates/kumi` | ネイティブの `kumi` コマンドとターミナルアプリ（`src/tui/`）、そしてモデルや実際の Live に対して任意で実行するチェック（`examples/`） |
| `crates/kumi-agent` | エージェント：ループ、セッション、DAW に依存しないコア（HISTORY、プラン、場所、FOCUS ビュー、ワークフロー）、MCP クライアント、すべての DAW の連携が共有する部分 |
| `crates/kumi-types` | すべての層が名指す型と設定：DAW のプロファイルと言葉、エージェントとツールの契約、エラー、場所、システム、バージョン |
| `crates/kumi-net` | Kumi がネットワークに届く方法：システムのプロキシと信頼に従う HTTP クライアント、リクエストに答えがなかった理由、公開アドレスだけの Web クライアント、モデル呼び出しのエラー |
| `crates/kumi-media` | オーディオ（デコード、解析、音のマッチング、DSP）、音声入力、メディアをデコードするプログラム（ffmpeg、yt-dlp、whisper.cpp）と、動画のフレーム、字幕、音声 |
| `crates/kumi-store` | セッションをまたいで Kumi が保持するデータのための SQLite データベース。1 スレッドから書き込み、並行して読み取る |
| `crates/kumi-genexpr` | Kumi の Max for Live ビルディングブロックのテストと、Hermes デバイスビルドの制限・出力段の検証に使う GenExpr インタプリタ。テストでも最適化してビルド |
| `crates/kumi-layout` | マップの配置（t-SNE）。同じ点列に対して決定的に計算し、テストでも最適化してビルド |
| `crates/kumi-ai` | モデルのクライアント：各プロバイダーとの通信、プロバイダーとそのモデル、サインイン、Kumi 自身が動かすモデル（ONNX Runtime）、ターンの所要時間、失敗した呼び出しの伝え方 |
| `crates/kumi-web` | Web と動画のツール：Web の検索と読み取り（ページ、PDF、GitHub、Max のパッチ）、チュートリアル動画の言葉・フレーム・音の視聴 |
| `crates/kumi-library` | プロデューサーのライブラリー（学習、検索、プリセット、Set、好み）、プラグインのフォーマットと役割、ディスク上のサンプル探し。各 DAW が自分のライブラリーの場所と構成を伝える |
| `crates/kumi-listening` | リスニング：聴いて測るもの、ジャッジとチェックリスト、エンジンのラウンド、リスニングモデルとそのスロット、スタイルの参照、記譜。再生とレンダリングは各 DAW が受け持つ |
| `crates/kumi-design` | サンプル群に対するサウンドデザイン（cross、fuse、stack、grow）。シード固定で、テストでも最適化してビルド |
| `crates/kumi-daw` | DAW のクレートがアプリに渡すものと受け取るもの：DAW のプロバイダー（DAW が何か、そしてブリッジの検出・インストール・確認・削除）、doctor のチェック、初回セットアップの DAW 側、各ステップが使う小さなポート（表示・質問・プログラムの実行） |
| `crates/kumi-common` | ランタイムの共通処理と、ソース互換の値の扱い |
| `crates/kumi-testkit` | テスト共通の補助（チェックアウトのパス、フィクスチャ、インプロセスのホスト）。dev-dependency 専用で、ほかのクレートに依存しない |
| `daws/ableton/kumi-daw-ableton` | Live のホスト側：Live との連携（Set の観察、変更と HISTORY、レンダリングと Kumi Ears、Hands、ライブラリーとマニュアル）、Max for Live デバイスのビルダー、そして Live のプロバイダー（`src/app/`：Live の検出・起動・確認、ブリッジのインストール・更新・ロールバック・削除、doctor・レポート・初回セットアップの Live 側） |
| `daws/ableton/ableton-mcp-server` | ネイティブの MCP ブリッジ、解析ワーカー、ライフサイクル、セットアップ、移行、診断 |
| `daws/ableton/remote-script` | Live の中で動く、ブリッジの Remote Script（`ableton_mcp_remote_script.py`、`AbletonMcpBridge/` エントリーポイント、Python のテスト） |
| `daws/ableton/live-extension` | Live 12.4 以降向けの Kumi の Live 拡張機能。Live の Extensions SDK の上に作られています（TypeScript で、独自の `package.json` を持ちます） |
| `daws/ableton/protocol` | `ableton-live-v1.operations.json`。ブリッジと Remote Script が共有する操作のレジストリ |
| `scripts` | リリースのビルダー、移行用のパッケージング、Mac のヘルパーのビルド、分離テストランナー、そして `npm run kumi` と `npm run setup` が使う `native-kumi.mjs` |
| `daws/own/daw-mcp-server` | REAPER、Renoise、SoundCraft のための Kumi のホスト（`daw-mcp-server --daw reaper\|renoise\|soundcraft`）：stdio 上の MCP、変更のジャーナルと取り消し、聴くジョブ、離れていた間の変化。ほかの MCP クライアントからも使えます |
| `daws/own/kumi-daw-own` | 独自ブリッジの連携（REAPER、Renoise、SoundCraft）が共有するホスト側：Kumi 独自のブリッジを通した連携、変更のエンジンとその取り消し、離れていた間の変化、聴くこと、オーディオから MIDI とステム、インスタントフレーズ、図と FOCUS ビュー、残したスクリプト、ラウドネス仕様に合わせた書き出し、各ブリッジの検出・インストール・確認・削除を担うプロバイダー（`provider`） |
| `daws/reaper/kumi-daw-reaper` | REAPER のホスト側：Kumi 独自のブリッジを通した連携、REAPER だけのツール（アイテムのバリエーション、書き出し、ルーティング）、ライブラリーの場所、プロバイダーに渡す値（`PROVIDER`） |
| `daws/reaper/reaper-kumi` | Kumi の REAPER 拡張機能（`reaper_kumi`）。`sdk/` に同梱した REAPER の SDK ヘッダーでビルドします |
| `daws/own/daw-bridge` | Kumi 独自のブリッジ（REAPER、Renoise、SoundCraft）が共有するもの：ループバックの通信（`kumi-daw/1`）、そのハンドシェイクと認証、ディスカバリー、DAW の検出、doctor のチェック、ブリッジのファイルのライフサイクル |
| `daws/renoise` | Kumi の Renoise ツール（`com.kumi.Bridge.xrnx`、Lua）と、Renoise の API のモックに対するそのテスト |
| `daws/renoise/kumi-daw-renoise` | Renoise のホスト側：Kumi 独自のブリッジを通した連携、Renoise だけのツール（行とフレーズのバリエーション、サンプルマップ、チョップ、ジャムの整理、ブレイクのレイヤー）、ライブラリーの場所、プロバイダーに渡す値（`PROVIDER`） |
| `daws/soundcraft/soundcraft-kumi` | SoundCraft の隣で動く Kumi のブリッジ（Kumi のホストが起動するプログラム）：SoundCraft の制御チャネルのクライアントと記録済みベクター、SoundCraft の起動、`kumi-daw/1` |
| `daws/soundcraft/kumi-daw-soundcraft` | SoundCraft のホスト側（実験的かつ読み取り専用、`--daw soundcraft` でのみ使用）：Kumi 独自のブリッジを通した連携と、その `Beside` プロバイダー |
| `hermes-plugin` | Hermes Agent プラグインとしての Kumi：`kumi serve --stdio` 上で動く自己完結の Python（標準ライブラリのみ）、フィクスチャランタイムに対するテスト、`ui/` 内の Desktop/ダッシュボード UI バンドル（Hermes カタログはこのフォルダーだけを単独でインストール） |
| `plugin-formats` | Kumi が組み込むプラグインのプリセット形式のカタログとレイアウト |
| `install.sh`、`install.ps1` | インストーラー |

クレートはルートの Cargo ワークスペースを共有します。npm のワークスペースはありません。ブリッジは Kumi なしでも動きます。クレートの移植元である TypeScript 実装は、git タグ `v1.7.6` に残っています。

フォルダーを移したときは、移動先を `scripts/moves.toml` に記録します。移動より前に始めたブランチは `python3 scripts/dev.py rebase-moves` で追いつけます（リベースではなく main をマージするには `--merge`）。git が移ったフォルダーを追い、ブランチ自身の行にある古いパスが書き換えられ、残ったもの（コンフリクト、古いパスにあるファイル、ビルドエラー）が一覧になります。

## 各部分のやりとり

```text
kumi (crates/kumi, crates/kumi-agent)
  │  MCP over stdio: Kumi starts the bridge as a child process
  ▼
bridge (daws/ableton/ableton-mcp-server)
  │  ableton-loopback/v1: authenticated TCP on 127.0.0.1
  ├──► Remote Script inside Live (daws/ableton/remote-script/)
  │  local channel to the Extension Host
  └──► Kumi's Live extension (daws/ableton/live-extension), Live 12.4+

kumi (crates/kumi, crates/kumi-agent)
  │  MCP over stdio: Kumi starts its host for REAPER, Renoise or SoundCraft
  ▼
host (daws/own/daw-mcp-server --daw reaper|renoise|soundcraft)
  │  kumi-daw/1: authenticated TCP on 127.0.0.1 (daws/own/daw-bridge)
  ├──► Kumi's REAPER extension (daws/reaper/reaper-kumi), in REAPER's UserPlugins
  ├──► Kumi's Renoise tool (daws/renoise), in Renoise's Scripts/Tools
  └──► Kumi's SoundCraft bridge (daws/soundcraft/soundcraft-kumi), beside SoundCraft (experimental, read-only)
```

- Kumi は、`full` デプロイメントポリシーと、使うツールだけをちょうど並べた許可リスト（`ABLETON_MCP_TOOL_ALLOW`）を指定してブリッジを起動します。モデルはいくつかのブリッジの読み取りを直接呼び出し（`crates/kumi-agent/src/mcp/allowed_tools.rs` の `MODEL_TOOLS`）、残りは Kumi 自身のツールが呼び出します。
- ブリッジのルーター（`daws/ableton/ableton-mcp-server/src/bridge/router.rs`）は、各操作を Remote Script に送るか、その操作を拡張機能しか持っていない場合は拡張機能に送ります。Live の Developer Mode のせいで拡張機能が起動されない場合、ブリッジは Live の Extension Host を自分で起動できます。
- `kumi bridge` はブリッジのライフサイクルコマンドを通じてブリッジを Live にインストールし、その後は `Remote Scripts/AbletonMcpBridge/bridge-reference.json` を通じてブリッジを見つけます。

## セットアップ

Rust、Cargo、Python 3.11 以降、git を用意して：

```sh
cargo build --release --locked --workspace --bins
cargo run --release -p kumi --
cargo run --release -p kumi -- bridge --allow-dirty   # Live を閉じた状態で
```

`npm run setup` と `npm run kumi -- ...` も引き続き使えます。Cargo がインストールされていればこのチェックアウトを Cargo でビルドし、なければ対応する公開済みのネイティブ版に引き継ぎます。Node.js が必要なのは、これらのコマンド、Live 拡張機能、一部のテストで、ネイティブのアプリケーションには必要ありません。

チェックアウトは、インストール済みの Kumi と `~/.kumi`（設定、サインイン、会話、ブリッジの状態）を共有します。`--allow-dirty` を付けると、コミットしていない変更のあるチェックアウトから `kumi bridge` がブリッジをインストールできます。Windows で開発者モードも管理者権限のシェルもない場合、シンボリックリンクを作るテストはスキップされるか失敗します。CI のランナーではシンボリックリンクを作れます。

## ビルド、テスト、計測

ネイティブのチェックはリポジトリのルートから実行します。分離ランナーは、一時的なホームで、すべてのテストを cargo-nextest で一つずつ別のプロセスで実行します：

```sh
npm ci --prefix crates/kumi-agent/tests/support   # 初回のみ：一部のテストが使う公式 SDK
cargo build --locked --workspace --all-targets
sh scripts/test-isolated.sh                 # PowerShell: ./scripts/test-isolated.ps1
sh scripts/test-isolated.sh -p kumi-daw-ableton -E 'test(/^hands_transport::/)'
python3 -m unittest discover -s scripts/tests -p 'test_*release.py'
```

性能の基準は、最適化したバイナリで、カバレッジやほかの重いビルドとは別に実行してください。ベンチマークを始める前に、隣接する解析ワーカーをビルドします：

```sh
cargo build --locked --release -p ableton-mcp-server --bins
cargo run --locked --release -p ableton-mcp-server --bin ableton-mcp-benchmark
```

ベンチマークは JSON の測定結果を出力し、基準を満たさないと 0 以外のコードで終了します。メモリーの欄は追跡した Rust の割り当て量で、V8 のヒープ、external、ArrayBuffer を分けて測ったものではありません。デバッグビルドの時間は、リリースの性能の根拠にはなりません。

そのほかのテストと、モデルや本物の Live に対するオプトインのチェックについては、[テスト](TESTING.md)を参照してください。

## Kumi の開発

**変更ファミリー**（独自の HISTORY の行と取り消しを持つ、変更の種類）は、`CHANGES`（`daws/ableton/kumi-daw-ableton/src/changes.rs`）のエントリーです。メタデータは `assets/changes.json` から読み込み、要約は `changes/summaries.rs` と `changes/more_summaries.rs` にあります。エントリーには、Kumi のツール、ブリッジのプレビューと適用、ファミリー（HISTORY と NOW が描く、決まった絵柄のうちの一つ）、モデル向けの説明、そしてわかりやすい言葉の要約が入ります。古いブリッジが拒否する場合は `since`（それが動作する最初のブリッジのリリース。`bridge_version.rs` にあります）を、Live に元に戻す手段がない場合は `permanent` を付けます。テストはすべてのファミリーについて、ツールが一意であること、素のプレビューからタイトルが作れること、説明がモデルに確認を求めないこと、ブリッジのツールがホスト専用であることを確認します。提供する前に、実際の Live で取り消しも含めて実行してください（`accept_live` の example）。

**アクション**（Set への変更ではなく、取り消すものがないもの。再生など）は、`actions.rs` の `ACTIONS` に入れ、メタデータは `assets/actions.json` に置きます。

変更の評価（`eval_changes` の example）は、ブリッジのツールスキーマをそのカタログから読み込むので、スキーマが変わっても作り直すものはありません。

ターミナルアプリの設計と基盤については、[コマンド、キー、画面](KUMI_TUI.md#設計メモ)にあります。

## ブリッジの開発

ブリッジのモジュールは `daws/ableton/ableton-mcp-server/src` にあります（モジュール `x` は `x.rs` で、その部品は `x/` にあります）。

| モジュール | 内容 |
| --- | --- |
| `host` | MCP のディスパッチ、厳密なツールスキーマ、トランザクション、取り消しと回復 |
| `protocol` | 両方のプロトコルバージョンの MCP ワイヤー処理（`mcp`、`stdio`）。唯一のツールカタログ（`tool_catalog`：スキーマ、アノテーション、各ツールに必要な機能、デプロイメントポリシークラス）。Live の操作レジストリ（`registry`：レジストリとそのハッシュの読み込みと検証） |
| `live` | Live の型とアダプター、そしてシミュレーター（その部品は `simulator/` にあります） |
| `bridge` | 認証付きループバッククライアント（`remote_adapter.rs`）、ルーター、拡張機能のチャネル、ランチャー、フォルダー |
| `transactions` | バッチ、デバイスの状態、Session MIDI、ディスカバリのヘルパー |
| `analysis` | 隔離されたワーカーでのオーディオ解析（`runner`、`job_worker`）、ラウドネスの規格、診断、キー推定、リファレンスとの比較 |
| `lifecycle` | 設定とシークレット（`delivery`）、インストール、アップグレード、ロールバック、セットアップ、移行、診断 |
| `project` | 保存された Set（`als`）、Set のスナップショットと差分（`semantic`、`semantic_diff`）、Live のライブラリデータベース（`library_search`、`sqlite_reader`） |
| `follow_actions` | オプションの [Willington](WILLINGTON_INTEGRATION.md) の Follow Actions |

**契約ルール。**

- ワイヤープロトコルは `ableton-loopback/v1` です。正規 JSON（キーはソート、負のゼロは正規化）、リクエストとレスポンスの HMAC-SHA256、上限のあるフレームとコレクション、シーケンス番号、そして Remote Script が起動するたびに変わるエポックを使います。詳細は `daws/ableton/remote-script/README.md` にあります。
- `daws/ableton/protocol/` のレジストリが唯一の操作一覧です。ホストと Remote Script はそれぞれこれをハッシュし、両者が一致しなければ Live は接続しません。ホストのテストが Remote Script のハッシュ処理を実行して、両者が等しいことを保ちます。操作名やハッシュをほかのソースファイルに決してコピーしないでください。
- 変更は、プレビュー、適用、取り消しを持つ用途別の操作を通じて行います。唯一の例外は `python.run`（`live_run_python`）で、Live のメインスレッドで Python を実行し、元に戻す手段は Live の取り消しだけです。これには独自のポリシークラス `python` があり、`full` プロファイルでのみ許可されます。
- ブリッジ内部の `get(ref)` は固定の行に対する上限付きのシリアライザーであり、Live のオブジェクトモデルの汎用リーダーではありません。MCP の読み取りは用途別のままにします。
- Remote Script は Live に関わる作業をすべて Live のメインスレッドで行います。Live の表示ティックの中で（ティックの合間は Live 自身のタイマーで）、時間の上限内に、ソケットを自分で処理します。ほかのスレッドは、診断ファイルの書き込みとリアルタイム UDP の受信だけです。新しいエポックは、それ以前のすべての参照とカーソルを無効にします。Remote Script が認識できない Live の形状は利用不可として報告し、決して偽装しません。
- stdout には MCP プロトコルだけを流します。診断は stderr に出し、リクエストのデータは含めません。
- プロセスを使う操作は `AsyncLiveAdapter` を使います。シミュレーターには同期メソッドも残っています。互換性の作業は両方の経路に対してテストしてください。
- テストは、実行中の Live、デバイス、特定のマシン、ローカルにしかない資料を決して必要としません。新しい操作にはすべて、不正な入力と回復を含めてテストを付けます。

**MCP のバージョン。** ブリッジは `2025-11-25`（initialize の後にリクエスト）と `2026-07-28`（リクエストごとの `params._meta` にプロトコルバージョンとクライアントの機能、さらに `server/discover`）の両方に対応します。一つのプロセスはどちらか一方を使います。未知のバージョンには `-32022`、不正なメタデータには `-32602` を返します。新しいバージョンの結果は `resultType: "complete"` を持ち、JSON を `structuredContent` でも返します。新しいバージョンにはプッシュがありません。`live_subscribe` は古いバージョンでのみ動き、新しいクライアントはポーリングします。クライアントのメタデータが Live へのアクセスを与えることは決してありません。[仕様](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning)を参照してください。

## Live 拡張機能の開発

`daws/ableton/live-extension` は TypeScript で書かれ、esbuild でバンドルされ、独自の `package.json` を持ちます。Live の Extensions SDK に対してビルドしますが、この SDK のライセンスは再配布を禁じているため、リポジトリには含まれていません。リポジトリのルートの `vendor/ableton-extensions-sdk-1.0.0-beta.1/` にコピーを置いてください（ビルドはその中の `package 3/dist/index.cjs` を読みます）。`daws/ableton/live-extension` で `npm ci` を実行してから `npm run build` を実行すると、`dist/extension.js` とその `.sha256` が書き出されるので、両方をコミットします。`npm run typecheck` にも SDK が必要です。SDK がない場合、ビルドは止まり、コミット済みのバンドルがそのまま残ります。`npm test` はバンドルをそのチェックサムと照合します。Live が拡張機能をどう実行するかの測定結果は[エビデンス](../evidence/live-extension.md)にあります。

## Willington のファイル

[Willington](WILLINGTON_INTEGRATION.md) のリポジトリは非公開です。Kumi が収めているのはそのランタイムファイルだけで、`vendor/willington/` にあります。このフォルダーが変わるのは、Willington の更新（後述）のときだけです。ファイルの隣には、Willington のライセンス表示（`LICENSE` または `LICENSE.md`。Kumi の MIT ライセンスはこれらのファイルには及びません）と `release.json` があります。

```json
{"schema": "kumi-willington-vendor/v1", "version": "0.4.0", "commit": "<Willington の 40 文字のコミット>",
 "files": {"WillingtonRuntime/__init__.py": "<SHA-256>", "LICENSE": "<SHA-256>"}}
```

`files` には、自分自身を除くフォルダー内のすべてのファイルが、どのプラットフォームのチェックアウトでも扱える名前で並びます。使えるのは ASCII の英字、数字、`.`、`_`、`-` だけで、Windows のデバイス名や末尾のドットは使えず、大文字と小文字だけが違う 2 つの名前も使えません。`scripts/build-native-release.py` は、`release.json` に載っていないファイル、SHA-256 が違うファイル、Willington のランタイムファイルではないファイルがフォルダーにあると、リリースを拒否します。認められるのは `WillingtonRuntime`、`WillingtonBindings`、`WillingtonDeviceTools`、`WillingtonRackZones`、`WillingtonEditing` の中の `.py`、`.json`、`.md`、`.pyd`、`.dylib` だけなので、ソース、ヘッダー、デバッグファイル、バイトコードのキャッシュが出荷されることはありません。`test_native_release.py` は CI でリポジトリのフォルダーに同じ確認を行い、`.gitattributes` はフォルダーをバイト単位でそのまま保ち、空白のチェックからも外します。

リリースは、これらのファイルをブリッジの Remote Script の中、`AbletonMcpBridge/willington/` に置きます。ネイティブライブラリは自分のプラットフォームのもの（Windows では `.pyd`、macOS では `.dylib`）だけで、合計 16 MiB までです。Linux のバンドルには入りません。ブリッジのインストールはそのフォルダーも一緒にコピーし、Python ファイルの隣に `__pycache__` のブロッカーを置くので、インストールされたツリーはインストールのレシートが記録したとおりに保たれます。インストールされたブリッジのうち 3 つのファイルは、リリースのものではなくプロデューサーのものです。`willington.json`、Follow Action のセルフテストのレシート（`willington/WillingtonBindings/self-test.json`）、ネイティブ編集のセルフテストのレシート（`willington/WillingtonEditing/self-test.json`）です。これらはブリッジのインストールの確認に影響せず、インストールのときに引き継がれます。ブリッジがこのフォルダーを Python のパスに加えるのは、`willington.json` が Willington をオンにしたときだけで、ブリッジの隣にインストールされたコピーより後になります。

**Willington の更新。** Willington の Bundle ワークフローは、ネイティブライブラリをそれぞれの対象プラットフォームでビルドし、マトリックスバンドルを各実行のアーティファクトとして残します。更新には、Willington の `main` へのプッシュで実行されたものを使います。

1. 実行を見つけます：`gh run list -R xonedsp/willington -w Bundle -b main -e push -s success`。
2. `main` から作った `willington/<任意の名前>` という名前のブランチで、`python3 scripts/vendor-willington.py --run <run>` を実行します。実行が Willington の `main` へのプッシュで成功した Bundle の実行で、そのコミットが `main` にあること、アーティファクトが GitHub の記録したダイジェストと、バンドルがその SHA-256 と一致することを確認し、そのコミットの Willington のライセンスを取得します。新しいフォルダーがリリースの確認をパスしたときだけフォルダーを置き換え、コミット、実行、アーティファクトのダイジェストを表示します。
3. ほかに何も変えないプルリクエストを、表示された内容を書いて開きます。`Willington files` がパスするのは、このリポジトリの `willington/` ブランチから出たリポジトリ所有者のプルリクエストだけで、Installer は 6 つのプラットフォームすべてでビルドとインストールを行います。

レビューする人は `python3 scripts/vendor-willington.py --check <run>` で更新を確認できます。実行からフォルダーを作り直し、ファイルごとに比べます。

ライブラリは CI がビルドするので、ハッシュが Live で検証されたものと違うことがあります。更新は、それを出荷するリリースの前に Live で確認し、そのライブラリについて [Follow Action のセルフテスト](WILLINGTON_INTEGRATION.md#follow-action-のセルフテスト)を実行してください。

## リリース

**コミットとプルリクエスト**の件名は、何が変わったかを平易な英語で書き（"Kumi: talk to it while it works"）、Conventional Commits の接頭辞は付けません。作業はブランチで行い、プルリクエストで `main` にスカッシュマージします（件名の末尾に `(#N)` が必要で、`scripts/release.py` がそこから PR を読み取ります）。プルリクエストでは、バージョンを上げたり `CHANGELOG.md` を編集したりしないでください（`release.py` は `## Unreleased` セクションがあるとリリースを拒否します）。代わりに、PR 本文に `Changelog:` の行を書きます（内部作業は `Changelog: none`、ブリッジごとの見出しに入れる行は `Changelog (bridge):`、`Changelog (reaper):`、`Changelog (renoise):`。SoundCraft のプログラムは通常の `Changelog:` 行を使います）。Live 拡張機能が変わった場合は、そのバンドルと `.sha256` を再ビルドしてコミットします。

**Kumi のリリース**は、`gh` にリポジトリの管理者としてサインインした状態で、どのチェックアウトからでも実行できる一つのコマンドです。リリースするコミットの `main` の CI がグリーンになってから実行します。プルリクエストはテストを実行しないので、`main` での実行が変更をテストする最初の実行になり、`--go` はグリーンになるまで拒否します：

```sh
python3 scripts/release.py          # ドライラン：バージョン、CHANGELOG の項目、リリースノート、チェックを表示
python3 scripts/release.py --go     # リリース
```

- **出荷するもの**は、前回のタグ以降の `main` から読み取ります。マージされた各プルリクエストの `Changelog:` の行を、書かれたとおりに使います（"none" は何も加えません）。プルリクエストがブリッジを変え、Kumi のクレートやインストーラーを変えていない場合、その行はブリッジの見出しの下に入ります。両方を変えるプルリクエストでは、ブリッジについての行を `Changelog (bridge):` と書きます。ドライランは各行の入る場所を表示します。
- **What's new**：Kumi は `CHANGELOG.md` を組み込み、アップデート後に初めて起動したとき、リリースのリスト項目を **What's new** として表示します（最大 5 件、新しいリリースから。残りは `/changelog`）。段落（同梱ブリッジやテスト環境の行など）は表示されないので、`Changelog:` の各行がそこで読まれる一つの項目になります。プロデューサーが気づくことを、重要なものから書きます。
- **ブリッジ**は、プルリクエストが Live の読み込むもの（`daws/ableton/ableton-mcp-server`、ホストがリンクする `crates/kumi-common`、`daws/ableton/remote-script`、`daws/ableton/protocol`、`daws/ableton/live-extension`、`vendor/willington`。テストと Markdown は除く）を変えたときに新しいバージョンになります。`Cargo.lock` にあるホストの依存関係が変わるとドライランがそう伝えるので、そのときは `--bridge` でブリッジを新しいバージョンにします。
- **REAPER の拡張機能と Renoise のツール**も同じように、プルリクエストがその DAW の読み込むもの（`daws/reaper/reaper-kumi` とそれがリンクする `daws/own/daw-bridge` の部分、または `daws/renoise/com.kumi.Bridge.xrnx`）を変えたときに新しいバージョンになります。`--reaper` と `--renoise` はどの場合でも新しいバージョンにし、`--no-reaper` と `--no-renoise` はそのままにします。`--no-bridge` は Live のものだけです。`Changelog (reaper):` か `Changelog (renoise):` と書いた行は、その見出しの下に入ります。`--go` では、`daws/reaper/reaper-kumi/Cargo.toml` と `Cargo.lock`、ツールの `payload/version.lua` と `manifest.xml` のバージョンが進み、三つの `KUMI_GUIDE.md` にあるそれぞれの ships-with の行も進みます。前のリリースになかったものはそのバージョンのまま出荷され、その行にはすでにこのリリースが書かれています。`scripts/daws.toml` が、リリースとパッケージングのスクリプトのためにこれらのブリッジを並べています。そこに加えた DAW には、それぞれのフラグ、見出し、ships-with の行が付きます。そこにある `program`（SoundCraft の `soundcraft-kumi`）には何も付きません。`kumi` の隣で出荷され、Kumi のクレートと一緒に、その `Cargo.toml` と `Cargo.lock` で Kumi のバージョンになります。
- **バージョン**は次のパッチです。`--minor` か `--version X.Y.Z` で別のものを選べます。
- **`--go` を付けると**、`release/vX.Y.Z` に "Kumi X.Y.Z: the changelog, READMEs and versions" をコミットします。ルートの `package.json`、バージョンを表示するプログラム（`kumi`、`daw-mcp-server`、`soundcraft-kumi`）の Cargo マニフェスト、`Cargo.lock` のバージョン（パッケージングのテストがこれらが等しいことを確認します。その下のクレートは自分の番号のままで、`kumi` が起動時にバージョンを渡します）と、変わった場合はブリッジのバージョン、3 つの README の Status の行、3 つの `KUMI_CHANGES.md` の「Bridge versions」の下にある同梱するブリッジの行、`CHANGELOG.md` の `## X.Y.Z — date` の項目です。続いてプルリクエスト "Kumi X.Y.Z" を開き、その CI を待たずに（変えるのはバージョンとノートだけで、`main` の CI もそれに対して実行されます）管理者のバイパスで "Kumi X.Y.Z (#PR)" としてマージし、マージコミットに `vX.Y.Z` のタグを付けてプッシュし、リリースノート付きの下書きのリリースを作ります（`--summary` でノートの冒頭に一文を加えられます）。
- **タグの Installer の実行**が、macOS、Linux、Windows の Intel と ARM 向けのネイティブバンドルをビルドし、インストールと移行をテストし、ターゲットごとのバンドル（`.tar.gz` と `.tar.xz`）とマニフェスト、互換用の `kumi.tar.gz`、`kumi-release.json`、`SHA256SUMS`、インストーラーを添付し、`release.py` がノートを書いていて（ノートの最後に `<!-- kumi:release-notes -->` があります）、インストーラーが両方添付されている場合はリリースを公開します。そうして初めて、インストーラー、`kumi update`、更新確認がそのリリースを認識します。手でプッシュした「ノートは後で」のタグなど、ほかの下書きは、だれかが公開するまで下書きのままです。
- **Discord**：リリースを公開した実行は、続けてそのノートをアナウンスチャンネルに投稿します。投稿にはリポジトリのシークレット `DISCORD_RELEASES_WEBHOOK` の Webhook を使います（`scripts/discord_release.py`）。シークレットがなければ何も投稿せず、投稿に失敗してもリリースは失敗になりません。公開済みのリリースのノートは、「Release notes to Discord」ワークフローで手動でも投稿できます。

**ネイティブリリースのローカルでの準備**（コミット済みの変更がない状態で）：

```sh
python3 scripts/build-hands.py              # macOS のみ。ユニバーサルでアドホック署名のヘルパーを target/hands/ に作成
MACOSX_DEPLOYMENT_TARGET=13.0 python3 scripts/build-native-release.py --target aarch64-apple-darwin --out release/native/aarch64-apple-darwin
python3 -m unittest discover -s scripts/tests -p test_native_release.py
```

ホストの Rust のターゲットトリプルを使ってください。Apple Silicon の Mac では、`--target x86_64-apple-darwin` で Intel 向けのバンドルをクロスビルドできます。ビルダーはロックしたリリースビルドを実行し、ブリッジのアーティファクトを、コミット、Cargo のロックファイル、ビルドレシピ、正確なファイルハッシュに結び付けます。`--profile ci-release` は、ビルドを速くするために、リリースプロファイルのプログラム全体の最適化を省きます。公開されることはありません。公開するバンドルは常に既定の `release` を使います。Mac のバンドルには `target/hands/` にある最新のヘルパーが必要で、ほかのバンドルはそれを含みません。サーバーと解析ワーカーは必ず一緒に配布します。`--binaries-dir` は既存のバイナリをパッケージするだけで、それがリリース用の最適化でビルドされたことは保証しません。

集約の手順では、既存の Node 24 インストールが読むマニフェストを保ちます：

```sh
python3 scripts/build-migration-release.py release/native/*/kumi-release.json --node 24.21.0 --out release/installer
export KUMI_LEGACY_APP="$(python3 scripts/fetch-legacy-release.py)"
KUMI_NATIVE_RELEASES="$PWD/release/installer" python3 -m unittest discover -s scripts/tests -p test_migration_release.py
```

リリースのワークフローが選んだ実際の Node 24 のバージョンを使ってください。移行テストは、最後の JavaScript リリースである Kumi 1.7.5 を実行します。`fetch-legacy-release.py` はその公開済みのバンドルをダウンロードし、SHA-256 を確認して展開し、そのフォルダーを出力します。すべてのテストが実行されるよう、Node 24 で、両方の変数を設定して実行してください。

新規インストールはネイティブのターゲットを選び、Node をダウンロードしません。既存の Node 24 インストールは、`kumi update` の際に小さな互換起動処理（`scripts/migration/kumi.mjs`。どのバンドルにも `apps/kumi/bin/kumi.mjs` として入っています）を受け取り、それが自分のプラットフォーム用のネイティブバンドルだけをダウンロードして展開します。管理下の Node は、ロールバックと任意の YouTube チャレンジ処理用に残ります。Windows では、ネイティブ版の初回起動で古いランチャーを置き換えます。それを実行中の cmd は、新しいランチャーの詰め物の行から再開して終了します。古い Node メジャーでは、同じ `KUMI_HOME` でインストーラーの再実行が必要な場合があります。

**ブリッジ**には独自のリリースはありません。ブリッジは各 Kumi リリースに同梱されます。リリースに何が含まれ、どう確認されるかは[配布](DISTRIBUTION_POLICY.md)にあります。

## ドキュメント

`docs/en` のすべてのドキュメントには、日本語版と中国語版が `docs/ja` と `docs/zh-CN` にあり、README には `README.ja.md` と `README.zh-CN.md` があります。ある言語への変更は、同じプルリクエストで 3 言語すべてに入れます。ブリッジのドキュメント（その README と、`scripts/build-native-release.py` の `DOCUMENTS` に並んでいる `docs/en` の 14 ページ）はブリッジと一緒にパックされるので、名前は固定で、リンクは解決できなければなりません。パッケージングのテストがそれを確認します（[テスト](TESTING.md#ドキュメント)を参照）。

## 先行事例

ブリッジは、ほかの Ableton MCP サーバーを出発点にしています：[bschoepke/ableton-live-mcp](https://github.com/bschoepke/ableton-live-mcp)、[uisato/ableton-mcp-extended](https://github.com/uisato/ableton-mcp-extended)、[Simon-Kansara/ableton-live-mcp-server](https://github.com/Simon-Kansara/ableton-live-mcp-server)、[jasper-zheng/ableton-sdk-mcp](https://github.com/jasper-zheng/ableton-sdk-mcp)、[ahujasid/ableton-mcp](https://github.com/ahujasid/ableton-mcp)。
