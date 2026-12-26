<p align="center">
  <img src="docs/assets/kumi-logo.svg" alt="kumi" width="300">
</p>

<p align="center">
  <a href="https://github.com/user1303836/kumi/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/user1303836/kumi/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <a href="https://github.com/user1303836/kumi/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/user1303836/kumi?label=release"></a>
  <img alt="Ableton Live 12" src="https://img.shields.io/badge/Ableton%20Live-12-111111">
  <img alt="REAPER 7" src="https://img.shields.io/badge/REAPER-7-111111">
  <img alt="Renoise 3.5" src="https://img.shields.io/badge/Renoise-3.5-111111">
  <img alt="Native Rust runtime" src="https://img.shields.io/badge/runtime-native%20Rust-555555">
  <a href="LICENSE.md"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue"></a>
  <a href="https://discord.gg/F3js89Rcxf"><img alt="Discord" src="https://img.shields.io/badge/Discord-join-5865F2?logo=discord&amp;logoColor=white"></a>
</p>

<p align="center">
  <a href="README.md">English</a> · <a href="README.zh-CN.md">简体中文</a> · 日本語
</p>

**Kumi は、DAW の中であなたと一緒に作業する汎用の AI エージェントです。** 現在は Ableton Live、REAPER、Renoise に対応し、どの DAW でも同じことができます。プロジェクトを読み、その中のほぼすべてを変更し、結果を聴き、あなたの音、好み、癖を学びます。ターミナルで動くチャットに、普段の言葉で頼みます。Kumi は変更を計画して実行し、各ステップを取り消し付きで履歴に残します。使うほどに、Kumi はあなたの作業のしかた、好み、プロデューサーとしてのパターンをよく知るようになります。

https://github.com/user-attachments/assets/f53fe0be-c9a9-476e-a1d5-efe3dc429526

## クイックスタート

Mac ではターミナル、Windows では PowerShell で、コマンド一つで始められます。

Mac または Linux：

```sh
curl -fsSL https://github.com/user1303836/kumi/releases/latest/download/install.sh | sh
```

Windows：

```powershell
irm https://github.com/user1303836/kumi/releases/latest/download/install.ps1 | iex
```

Kumi のガイド付きセットアップに従ってください。

次回からは、ターミナルを開いて `kumi` と入力し、DAW（Live、REAPER、Renoise。Kumi の前でも後でもかまいません）を開きます。Kumi は開いている DAW につながります。

> [!NOTE]
> Kumi はターミナルのウィンドウで動きますが、コマンドを知っている必要はありません。例文をクリックすると、編集してから送信できます。`/` でコマンドを探したり、`@` でトラックやデバイスを選んだりできます。テキストはドラッグするだけでコピーでき、ダブルクリックで単語をコピーできます。時間のかかる作業では、直前に終わった内容と現在の作業が表示されます。Ctrl+O で進行中の作業の詳細を確認できます。
>
> Kumi の作業中は Tab で添付ファイルごと次のメッセージを予約します。待機中のメッセージはクリックで編集でき、Esc で作業を止められます。
>
> F1 でヘルプを開き、Ctrl-F で検索します。F2 で設定を開いて検索し、F3 で添付ファイルを確認できます。下書きはそのまま残ります。Ctrl-R で送信履歴を検索し、↑↓ で候補を移動します。`/model` などの一覧では、文字を入力して絞り込み、行をクリックして Enter で決定します。

## Kumi に頼めること

- **制作上の判断を記録する。** たとえば `/memory project テンポ | テンポの変化は耳で決める`。直近のモデル呼び出しで選ばれた記録は `/memory why` で確認できます。
- **プロジェクトを調べる。** `/study ルーティングとオートメーションをたどって` と頼むと、Kumi がプロジェクトごとにレポートを保存します。調査結果を保存しない場合は `/readonly` を使います。
- **チュートリアルから音を作る。** YouTube のリンクを貼ると、Kumi がビデオを見て、その内容を新しいトラックに組み立てます。
- **ミックスを直す。** 「ベースはこもっている？」と聞くと、Kumi が聴いて、ぶつかっているものを見つけて直し、変更のたびに聴き直します。
- **リファレンスに合わせる。** 好きな曲を渡すと、Kumi がいくつかのバージョンを試し、それぞれをその曲と比べて採点し、いちばん良いものを磨き上げます。
- **音を生成し、オーディオを MIDI にする。** `/audio` で [Mirelo](docs/ja/KUMI_GUIDE.md#mirelo-と自分で動かすオーディオモデル) の利用に同意すると、テキスト・ビデオからの効果音、延長、区間置換、採譜が使えます。タスクごとに許可を設定し、**Off** は明示的な Mirelo の指定も拒否します。自分のサーバーも使え、MuScriptor は MIDI に対応します。
- **プラグインのプリセット作成とマスタリング。** FabFilter の現行製品と旧製品を含む組み込みの VST3 形式を使い、DAW 標準デバイスの前に適切なインストール済みプラグインを確認します。作業を続けながら、Kumi にバックグラウンドでプリセットを作ってもらえます。[対応形式と制限](plugin-formats/README.md)。
- **デバイスを作る。** Max for Live のエフェクトやインストゥルメントを言葉で説明すると、Kumi が作ってトラックに載せます。
- **自分の音を探す。** 「これみたいな埃っぽいスネア」「いつものボーカルチェーン」：Kumi はあなたのサンプル、プリセット、プロジェクトを知っています。
- **音を地図にする。** `/map` はあなたのサンプルと曲を、似たものどうしが近くに来るように並べます。点を指せばその音を聴けます。気に入った音をパレットに集めておくと、「パレットからもっと暗いキックを」と頼んだときに Kumi がそこから選び、パレットをまるごとキットとして読み込むこともできます。
- **雑用を片づける。** 名前の変更、色付け、ルーティング、サイドチェイン、グループ化、フリーズ、バウンス、書き出し。

3 つの DAW のどれでも同じように、それぞれの DAW の言葉で動きます：[DAW ごとにできること](docs/ja/DAWS.md)。

## よくある質問

<details>
<summary><b>コードを書ける必要はありますか？</b></summary>

いいえ。Kumi とは普段の言葉で、文字でも声でもやり取りできます。コードが必要な作業（Live では Python、REAPER と Renoise では Lua）は、Kumi が自分で書いて実行します。

</details>

<details>
<summary><b>プロジェクトを壊されませんか？</b></summary>

変更はすべて Kumi の履歴に並び（「Tempo 120 → 124 BPM」）、ほとんどには個別の取り消しが付きます。Live では、一つの依頼が Live 自身の取り消しの 1 ステップにもなり、大きな変更や削除を伴う変更の前には、最後に保存した Set を Kumi がコピーしておきます。

</details>

<details>
<summary><b>対応する DAW とコンピューターは？</b></summary>

- macOS 13 以降、または Windows 10・11 上の Ableton Live 12
- macOS・Windows・Linux 上の REAPER 7 以降
- macOS・Windows・Linux 上の Renoise 3.5 以降

複数入っているときは、どれで作業するかをセットアップが尋ねます。あとから `/daw` で切り替えられます。

</details>

<details>
<summary><b>Hermes Agent から使えますか？</b></summary>

はい。Kumi は [Hermes Agent](https://hermes-agent.nousresearch.com) のプラグインでもあります。`hermes plugins install kumi`（Hermes v0.22.7 と v0.23.0 ではガイドを見てください）と `hermes plugins enable kumi` のあと、DAW 用に Kumi をセットアップするよう Hermes に頼んでください。エージェントは Hermes のままで、変更の前には毎回確認があり（承認をオフにしていない限り）、Kumi は HISTORY を記録します。Kumi が動いているあいだは取り消せます。詳しくは [Kumi for Hermes Agent](docs/ja/HERMES.md) を見てください。

</details>

<details>
<summary><b>どの AI を使いますか？費用は？</b></summary>

Kumi は無料のオープンソース（MIT）です。モデルはあなたが選びます：

- **ChatGPT のプラン：** アカウントでサインインします。Kumi はプランの利用上限の範囲で動きます。
- **API キー：** Anthropic、OpenAI、Google Gemini、OpenRouter と[ほか 20 のプロバイダー](docs/ja/KUMI_GUIDE.md#サインインとモデルの選択)。料金はプロバイダーに支払います。
- **ローカル：** Ollama、LM Studio、または llama.cpp や vLLM のような OpenAI 互換のサーバー。ツールを呼び出せるモデルを長いコンテキスト（Kumi は約 57k トークンを求めます）で動かせるハードウェアが必要です。
- **オーディオモデル：** Mirelo でジョブを作るたび、会話とは別にあなたのクレジットを使い、ジョブごとに通知します。API キーがあるだけでは有料利用を有効にしません。自分で動かすモデルには、それぞれのハードウェア費用とライセンスがあります。

`/effort` で、選んだモデルとプロバイダーで使える思考の段階を確認できます。

</details>

<details>
<summary><b>オーディオはコンピューターの外に出ますか？</b></summary>

音声の解析とライブラリーや音楽コレクションの索引作成はローカルで行い、会話モデルには測定値を送ります。`judge` で音の説明を求めた場合は、ゴールの開始時に最長 15 秒のモノラル音声を一度だけリスニングモデルに送ります。送信先は Gemini、OpenAI、または自分で指定したサーバーです。`/slots listening off` で止められます。依頼した生成・編集・MIDI 変換は `/audio` のプロバイダーを使います。Mirelo はオンボーディングとタスクごとの許可が必要です。ローカルに留めるには Mirelo を **Off** にして自分のコンピューター上のサーバーを選びます。ほかは[プライバシー](docs/ja/KUMI_GUIDE.md#プライバシーコンピューターの外に出るもの)にあります。

</details>

<details>
<summary><b>うまく動かないときは</b></summary>

`kumi doctor` がインストール、サインイン、ブリッジ、DAW への接続を調べ、直し方を伝えます。`kumi report` は [issue](https://github.com/user1303836/kumi/issues) に添付するファイルを作ります。

</details>

[ガイド](docs/ja/KUMI_GUIDE.md) · [コマンド、キー、画面](docs/ja/KUMI_TUI.md) · [Kumi がプロジェクトを変更するしくみ](docs/ja/KUMI_CHANGES.md) · [変更履歴（英語）](CHANGELOG.md)

## 現状

Kumi 1.24.88 は macOS の Ableton Live 12.4（ベータ）で確認しています。
Windows ではインストールと更新を確認済みですが、Live と一緒に使うのはまだ新しいです。
問題が起きたら `kumi report` を送ってください。
REAPER 7.82 と Renoise 3.5.4 は macOS で確認しています。Windows と Linux では、Kumi の拡張機能とツールの配置と拡張機能の読み込みを CI で確認していますが、そこで REAPER や Renoise と一緒に使うのはまだ新しいです。

## 開発

Kumi をソースからビルドするには、[DEVELOPMENT.md](DEVELOPMENT.md)（英語）と[開発者ガイド](docs/ja/DEVELOPER_GUIDE.md)を参照してください。

## ライセンス

[MIT](LICENSE.md)。他の人の成果から来た部分と、Kumi が取得するモデルについては [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) にあります。Ableton Live は Ableton AG の商標です。Kumi は Ableton、Cockos（REAPER）、Renoise、および対応するプラグインのメーカーと提携・関係・スポンサー契約・推奨関係を持ちません。製品名は互換性のあるソフトウェアを示すために使用しています。
