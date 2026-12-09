# Willington

[English](../en/WILLINGTON_INTEGRATION.md) · [简体中文](../zh-CN/WILLINGTON_INTEGRATION.md) · 日本語

Willington は、Live の Python API では届かない部分に手が届くネイティブプロバイダーのセットです。Session クリップの Follow Action、ラックのマクロのマッピングと名前、ラックのチェーンのゾーンです。Willington のランタイムファイルを収めたリリースからは、Kumi のブリッジがそれを Remote Script の中に持っています。それまでは[自分でインストール](#willington-を自分でインストールする)してください。どちらの場合も、`/willington` でオンにするまではオフです。各プロバイダーは、接続している Live のビルドそのものに合うバインディングを選びます。それ以外のビルドではツールが表示されないだけで、Kumi のほかの部分はこれまでどおり動作します。

## 追加されるもの

| Kumi のツール | ブリッジのツール | 編集の種類 | プロバイダー |
| --- | --- | --- | --- |
| `set_clip_follow_actions` | `live_follow_actions_preview/apply` | Session クリップの Follow Action の 10 個のフィールドすべて | WillingtonBindings |
| `edit_rack_mapping` | `live_willington_device_preview/apply` | `macro-name`、`variation-name`、`macro-mapping` | WillingtonDeviceTools |
| `map_modulator` | `live_run_python`（`live_willington_device_preview/apply` があるときに提供） | Live の LFO、Shaper、Envelope Follower（それぞれ 8 つの対象）と Expression Control（5 つ）のパラメータへのマッピング（Willington の `map_modulation`） | WillingtonDeviceTools |
| `edit_rack_mapping` | `live_willington_device_preview/apply` | `selector-zone`、`key-zone`、`velocity-zone` | WillingtonRackZones |

ブリッジが提供するのは、プロバイダーが書き込み有効の状態で読み込まれている編集の種類だけです。`live_willington_device_preview` は、それらの `kind` の値だけを並べます。どの編集でも、トランスポートが止まっている必要があります。

ラックの改善の中には、Willington が要らないものもあります。Live 自身のマクロのレイアウトでのラックの読み取り、インデックスによるバリエーションの呼び出しや削除、Live の Browser に Modulators カテゴリがないときの標準のモジュレーターデバイスへのフォールバックです。これらはどのブリッジでも動作します。

## オンとオフ

Kumi で `/willington` と入力します。`Remote Scripts/AbletonMcpBridge` の中、ブリッジの `__init__.py` の隣に `willington.json` を書き込み、DeviceTools と RackZones を編集つきでオンにします。ブリッジは Live を動かしたまま、1 秒以内にそれらを読み込みます。合格した[セルフテスト](#follow-action-のセルフテスト)があれば、Follow Action もオンになります。その編集にはセルフテストが必要で、Live はそのバインディングを取り外せないためです。もう一度 `/willington` と入力するとファイルを削除し、ブリッジは DeviceTools と RackZones をアンインストールして、Follow Action の書き込みをオフにします。Follow Action のバインディングは Live を再起動するまで残り、Kumi はそう伝えます。バインディングがオフのあいだは、Kumi が起動時にそう伝えます。

Kumi はモデルにも伝えます。バインディングがオフのときにその編集が必要な依頼があると、`/willington` でオンになることを一言添えます。オンのときは、Live で自分でマッピングするよう頼む代わりに、Kumi がマクロを、そして `map_modulator` で、読み込んだのと同じプランの中で Live のモジュレーターをマッピングします。

どの Live ビルドに対応するかは、手元の Willington のリリースによって決まります。Kumi のコピーなら、ブリッジのフォルダーの `willington/release.json` に書かれています。Willington の検証済みのバインディング：macOS ARM64 の Live 12.4.15b4、b5、b6、b7 と 12.4.25b1 用の Follow Action と DeviceTools、macOS ARM64 の 12.4.15b5/b6/b7 と 12.4.25b1 用の RackZones（および後述の `WillingtonEditing`）、そして Windows x64 の Live 12.4.15b5 用の前者 3 つです。Intel macOS には対応していません。各プロバイダーは、動いている Live プロセスの OS、アーキテクチャ、バージョン、実行ファイルのハッシュからバインディングを選び、ネイティブライブラリは動いている実行ファイルそのもの（macOS では Mach-O の UUID、Windows では CodeView の GUID）も確認します。

Follow Action を編集するには、選ばれたライブラリのセルフテストに合格していることも必要です。WillingtonBindings のフォルダーに、`"status": "passed"` と、そのライブラリの SHA-256 に等しい `library_sha256` を持つ `self-test.json` が必要です。これがないと Follow Action の編集だけがオフのままで、マクロ、名前、ゾーンの編集は動作します。

検証済みのプロファイルがないときは、そのコンポーネントだけが飛ばされます。1 つの設定で、b4 では Follow Action と DeviceTools を、b5 ではさらに RackZones も使えます。こうしたプロファイルがないことによる型付きの拒否は、Live のプロセスごと、コンポーネントごとにキャッシュされ、ログに出るのも 1 回だけです。

不正な設定、足りないアーティファクト、整合性のエラー、予期しない起動時の失敗、ほかに動いている持ち主のいずれかがあると、ネイティブの拡張は使えなくなりますが、通常のブリッジは動き続けます。Live のログ（Log.txt）には、原因と、実際に動いているプロバイダー、書き込みが有効なプロバイダーの名前が出ます。Follow のセルフテストがないか古いときは、Follow の書き込みだけがオフになります。

Remote Script が止まると、Follow Action の書き込みをオフにし、DeviceTools と RackZones をアンインストールします。Follow Action のバインディングはアンインストールできず、その Live プロセスに登録されたままになります。ブリッジが再び起動したときや、`/willington` のあとにプロバイダーを読み込み直したときは、書き込みをオフにした状態でそれを再利用します。

### willington.json

`/willington` がこのファイルを書き込みますが、自分で書くこともできます。通常のファイルで、オーナー専用、4 KiB 以下で、次のキーを持つ必要があります（`rackZones` と `editing` は省略可）。`/willington` が書き込む内容（合格したセルフテストがあれば `followActions` は true）：

```json
{"version": 1, "followActions": false, "deviceTools": true, "rackZones": true, "enableWrites": true}
```

| キー | 意味 |
| --- | --- |
| `version` | 常に `1` |
| `followActions` | WillingtonBindings を読み込む |
| `deviceTools` | WillingtonDeviceTools を読み込む |
| `rackZones` | 省略可。WillingtonRackZones を読み込む |
| `editing` | 省略可。WillingtonEditing を読み込みます。`/willington` は実際のライブラリに一致するセルフテストに合格した場合のみ `"editing": true` を追加します。 |
| `enableWrites` | 編集を許可する。`false` ではプロバイダーを読み込むが、編集は提供しない |

ブリッジは、このファイルが変わってから 1 秒以内に読み直します。Kumi を更新しても残り、ブリッジのインストールの確認にも影響しません。このファイルがなければ、素のブリッジです。

## Willington を自分でインストールする

Willington を収めたリリースより前や、まだ収めていないビルド（たとえば新しい Live のバージョン用）を使うには、Willington のマルチバージョンのバンドルを Live の Remote Scripts フォルダーの AbletonMcpBridge の隣にインストールします。必須の `WillingtonRuntime` と、使いたいプロバイダー、`WillingtonBindings`（Follow Action）、`WillingtonDeviceTools`（マクロとバリエーション。`get_macro_mapping` と `get_selected_variation_name` を提供している必要があります）、`WillingtonRackZones`（ゾーン）、`WillingtonEditing`（ネイティブ編集）です。手作業でコピーするときは、ランタイム、`build/<profile-id>/` フォルダー、マニフェストをそのまま残してください。そこにインストールしたプロバイダーは、Kumi 自身のコピーより優先されます。Live でスタンドアロンの Willington コントロールサーフェスをすべてオフにし、Live を再起動します。ブリッジはプロバイダーをほかの持ち主と共有しません。それから `/willington` でオンにします。

## Follow Action のセルフテスト

Live のビルドを切り替えたときや、選ばれた Follow のライブラリを置き換えたときは、やり直してください。このテストは WillingtonBindings を単独のコントロールサーフェスとして動かすので、[ブリッジの隣にインストールした](#willington-を自分でインストールする)コピーが必要です。ブリッジの中にある Kumi 自身のコピーは、Live の一覧に出ません。この手順は配布されたバンドルで使えます。ソースのチェックアウトや `manage.py` は要りません。スタンドアロンのテストは、今の Set にフィクスチャのトラックを作り、ネイティブの書き込みと Live の取り消しを行うので、使い捨ての Set を使ってください。

1. Live のコントロールサーフェスの設定で `AbletonMcpBridge` とスタンドアロンの Willington サーフェスを無効にし、Live を終了します。ネイティブの Follow のプロパティは、プロセスが終わるまで登録されたままです。
2. 使う予定の Live のビルドを起動し、再生を止めた状態で使い捨ての Set を開き、Willington のコントロールサーフェスとして `WillingtonBindings` だけを選びます。MIDI の入力と出力は None にします。インストールされた `status.json` が `"status": "registered"` を示しているはずです。
3. 次のコマンドでテストをキューに入れます。フォルダーの引数は、インストールした Bindings のフォルダーに置き換えてください。保留中のコマンドがあれば拒否し、古いレシートを削除するので、今回の実行と取り違えることはありません。

   ```sh
   python3 - '/path/to/User Library/Remote Scripts/WillingtonBindings' <<'PYTEST'
   import json, os, sys
   from pathlib import Path
   folder = Path(sys.argv[1]).expanduser()
   assert (folder / '__init__.py').is_file(), 'Not an installed Bindings folder'
   command = folder / 'command.json'
   assert not command.exists(), 'A command is already pending'
   (folder / 'self-test.json').unlink(missing_ok=True)
   temporary = folder / 'command.json.tmp'
   temporary.write_text(json.dumps({'action': 'self_test'}) + '\n')
   os.replace(temporary, command)
   PYTEST
   ```

4. 新しい `self-test.json` が `"status": "passed"` と `library_sha256` を持って完了するのを待ちます。実行中や失敗の報告では、書き込みは有効になりません。コマンドが失敗したら `command-error.json` を確認してください。ハッシュは、選ばれた `build/<profile-id>/libwillington.dylib`（従来のインストールではルートのライブラリ）と一致する必要があります。`shasum -a 256 '/full/path/to/libwillington.dylib'` でそのダイジェストを表示できます。レシートは、インストールした Bindings のフォルダーに残しておいてください。ブリッジの隣に何もインストールせず Kumi 自身のコピーを使うときは、同じライブラリのレシートを `AbletonMcpBridge/willington/WillingtonBindings/` に置いてください。Kumi を更新しても残り、ブリッジのインストールの確認にも影響しません。
5. スタンドアロンの `WillingtonBindings` コントロールサーフェスを None にし、Live を終了して再起動してから、`AbletonMcpBridge` を再び有効にします。使い捨ての Set は破棄します。スタンドアロンの Willington サーフェスを Kumi と一緒に選ばないでください。両方がネイティブのバインディングを持とうとします。Kumi は、`enableWrites: true` で Follow の書き込みを有効にする前に、自分が選んだライブラリに対してレシートを確認し直します。

## Follow Action

`live_follow_actions_preview/apply` は、Session クリップ 1 つの 10 個のフィールドすべてを設定します。有効、リンク、アクション A と B、確率 A と B、ループ回数、時間、ジャンプ先 A と B です。

- アクションは数値です。0 none、1 stop、2 again、3 previous、4 next、5 first、6 last、7 any、8 other、9 jump。ジャンプ先は 1 から数えるシーン番号です。
- 2 つの確率の合計は 100 です。片方だけを指定すると、もう片方は残りに設定されます。
- リンクしたタイミングではループ回数を使い、リンクしないタイミングでは拍単位の `time` を使います。
- トランスポートが止まっていて、クリップが録音中でない必要があります。
- シーンの Follow Action や、Live 全体の Follow Action のスイッチは変更しません。起動時の Legato には、クリップ設定のツール（Kumi では `set_clip`）を使ってください。

プレビューは 10 個のフィールドすべてを記録します。書き込みが途中で失敗すると、それまでに書いたフィールドは元に戻ります。取り消しは記録したフィールドを復元し、そのあとクリップが変わっていれば拒否されます。

## マクロ、バリエーション、マッピング

`ref` でラックを指定した `live_willington_device_preview/apply`：

| 種類 | 引数 | 補足 |
| --- | --- | --- |
| `macro-name` | `macroIndex`（0–15）、`name` | マクロの名前を変える |
| `variation-name` | `name` | 選択中のバリエーションの名前を変える。名前の付いたバリエーションが選択されている必要があります |
| `macro-mapping` | `targetRef`、`mappingIndex`（0–15、または割り当てを外す `null`）、`minimum`、`maximum`、`mappingKind` | このラックの中のパラメータをマクロに割り当てる |

マッピングの種類：

- `continuous` と `enum`：`minimum` と `maximum` はパラメータ自身の単位で、その範囲内で指定します。範囲は反転していてもかまいません。`enum` の両端は整数です。
- `boolean`：0 から 127 までの整数のマクロのしきい値で、`minimum` ≤ `maximum`。

`targetRef` は最新のディスカバリーで得たもので、このラック、その中にネストされたデバイス、またはそのチェーンのミキサーの中になければなりません。トランザクションは、名前、あるいはマッピングとパラメータの値とマクロの値を、関係する同一性とあわせて記録します。Live はマッピングされたパラメータの値を 1 ティック遅れて設定するので、マッピングはその値ではなく、マッピングとマクロの値でフェンスされます。書き込みはすべて読み戻され、一致しなければ正確に元に戻されます。取り消しは記録した状態を復元し、そのあとラックが変わっていれば拒否されます。これはトランザクション自身の取り消しで、Live の取り消しではありません。

## ラックのチェーンのゾーン

`ref` でラックを、`targetRef` でその通常のチェーンの 1 つを指定した `live_willington_device_preview/apply`：

| ラック | ゾーン |
| --- | --- |
| Audio Effect Rack | `selector-zone` |
| Instrument Rack、MIDI Effect Rack | `selector-zone`、`key-zone`、`velocity-zone` |

Drum Rack とリターンチェーンは拒否されます。ゾーンには 4 つの整数の端点 `minimum`、`fadeMinimum`、`fadeMaximum`、`maximum` があり、0–127（ベロシティでは 1–127）の範囲で、この順序（`minimum` ≤ `fadeMinimum` ≤ `fadeMaximum` ≤ `maximum`）を保つ必要があります。省略した端点は今の値のままなので、範囲を動かすときは両方のフェードの端点も指定する必要があるかもしれません。

プレビューは 4 つの端点すべてを記録します。適用と取り消しは、ラックとチェーンの同一性と、ゾーンの状態全体でフェンスします。指定どおりに読み戻せない書き込みは、正確に元に戻されます。

## 証拠

| プロバイダー | 実行 | Live | ブリッジ | 対象 |
| --- | --- | --- | --- | --- |
| Follow Action | [kumi-clip-follow-actions-b5.json](../evidence/kumi-clip-follow-actions-b5.json)、2026-09-30 | 12.4.15b5、macOS arm64 | 1.0.53 | 保存したテスト Set での Kumi の変更と取り消し、トランスポート停止中 |
| Follow Action、マクロ、マッピング | [willington-kumi-chat.json](../evidence/willington-kumi-chat.json)、2026-09-30 | 12.4.15b4 ARM64 | 1.0.52 | 実際の Kumi のチャット：Follow Action、マクロ名の変更、マッピング、それぞれを取り消し |
| ラックのゾーン | [rack-zones-b5.json](../evidence/rack-zones-b5.json)、2026-10-01、完了 2026-10-02 | 12.4.15b5（2026-09-24 ビルド）、arm64 | 1.0.66（Kumi のトランザクション） | 読み戻し、書き込み、取り消しとやり直し、保存と再オープン、Kumi の取り消し。完了時の検証で、信号のゲーティング、フェード、実際の Max からの呼び出しを追加 |

バリエーション名の変更と、反転した continuous と enum のマッピングは、ブリッジを直接使ってテストしました。Follow Action のスケジューリングと、Follow Action とマクロの編集が Set の保存と再オープンのあとも残るかどうかは、テストしていません。

ラックのゾーンの完了時の検証結果とレシートのダイジェストは、[公開の検証サマリー](../evidence/rack-zones-b5.json)にあります。信号のゲーティングのチェック 42 件、フェードの測定 49 件とそれによる向きの比較 14 件、実際の Max の `live.object` による書き込み・読み取り・復元のサイクル 7 回です。正式に採用した `live-12.4.15b5-arm64` のライブラリは、テストした候補のライブラリとバイト単位で同一です。測定には正規化した Live のメーターを使っています。正確な線形のゲイン、フェードの端点での無音、ノートを押さえたままの編集、複数のチェーンが重なるクロスフェード、ほかのビルドやプラットフォームについては主張していません。ラックのゾーンは、b4 では引き続きサポートされていません。完了時の生のレシートとハーネスは、非公開の Willington リポジトリの、サマリーに記録した不変のコミットに保管されています。その生のファイルはここでは公開していません。

ブリッジの自動テストは、残りを Live なしでカバーしています。プロバイダーがない場合、不正な設定、古い編集や競合する編集、部分的な書き込み、持ち主の扱いと再接続、応答の喪失です。

## 意図的に提供していないもの

Willington にはこれらのためのネイティブメソッドがありますが、安全に取り消せるようになるまで、Kumi は提供しません。

- **バリエーションの上書き**：バリエーションの名前だけでなく、保存されたマクロの値と有効マスクの全体を読み取り、復元する必要があります。
- **Drum Sampler のサンプルの直接置き換え**：今のサンプルの同一性とパス、そして置き換えで変わるものの復元が必要です。Browser を通じたプリセットやサンプルのロードは使えます。
- **ブリッジのトランザクションとしてのモジュレーターのマッピング**：ネイティブの変更はあとから落ち着くため、Live のスレッドと歩調が合いません。まず、落ち着いた状態の確認、ソースと対象の正確な持ち主の確認、キャンセル、復元が必要です。それまでは `map_modulator` が Kumi 自身の Python でマッピングし、HISTORY に記録します。Kumi の取り消しは、Kumi が埋めたスロットを、そのスロットがまだマッピングしたパラメータを保っている間だけ空に戻します（`map_modulation(slot, None)`）。別のマッピングを置き換えたマッピングは、Kumi が前のものを戻せないため kept になります。Live の取り消しが効くかどうかは確認されていません。

ネイティブメソッドがあるだけでは、取り消せる操作には足りません。ランタイムの記述子やプロトコルのエントリを追加するだけで、それを提供しないでください。

## ネイティブ編集とセルフテスト

Kumi は、`WillingtonEditing` がインストールされ、**Live 12.4.15b5、b6、b7 または 12.4.25b1 macOS ARM64** 用として検証されている場合に、グループ作成、Arrangement オートメーション、シーン/全体の Follow Actions、ノートごとの MPE を提供します。他のビルド、Intel macOS、Windows は対象外です。`/willington` は、インストール済みライブラリと一致する所有者専用の `self-test.json` がある場合だけ編集を要求し、プロバイダーは Live が実際に選択したライブラリとの一致を再確認します。記録がない場合や古い場合は編集を無効にします。更新は記録を保持しますが、ライブラリが変わったら再テストが必要です。

Live 12.4.15b6 ARM64 には、Willington のコミット `03b6efccd1c72ef816ae5be6f28ad33115ef3e9a`、またはそのプロファイルを含む後続のバンドルが必要です。古いバンドルを同梱する Kumi は更新するまで b6 に対応しません。`willington/WillingtonRuntime/matrix.json` に `live-12.4.15b6-arm64` の行があり、`status: "validated"` と必要なコンポーネントが記載されていることを確認してください。`willington/release.json` はバンドルのコミットを示します。[CI バンドルの検証記録](../evidence/willington-b6-import.json)には、自動読み込み、書き込み無効時の拒否、Kumi のネイティブ編集テストの結果があります。ローカルのセルフテスト記録は、選択したライブラリのハッシュと一致する必要があります。

Apple Silicon の Live 12.4.15b7 には Willington `5361914b1b79230e51c8f051b8b2122176e94adb`、または `willington/WillingtonRuntime/matrix.json` に検証済みの `live-12.4.15b7-arm64` 行と必要なコンポーネントを含む後続バンドルが必要です。古い Kumi バンドルは更新してください。`willington/release.json` は取り込んだコミットを示します。Windows は引き続き b5 プロファイルのみ対応します。[b7 CI バンドルの検証](../evidence/willington-b7-import.json)を参照してください。マクロ割り当て解除の1回の Undo は Live タイマーと Max LiveAPI で検証済みです。`_Framework.ControlSurface.update_display` コールバックでは別の Custom Action の Undo 項目が追加される場合があります。ローカルのセルフテスト記録は選択したライブラリのハッシュと一致する必要があります。

Apple Silicon の Live 12.4.25b1 には Willington `174da16cbe58e5eb8025a9217d0829866a8a1ac5`、または `willington/WillingtonRuntime/matrix.json` に検証済みの `live-12.4.25b1-arm64` 行と 4 つのコンポーネントすべてを含む後続バンドルが必要です。古い Kumi バンドルは更新してください。`willington/release.json` は取り込んだコミットを示します。Windows は引き続き b5 プロファイルのみ対応し、ローカルのセルフテスト記録は選択したライブラリのハッシュと一致する必要があります。

`group_tracks`, `set_scene_follow_actions`, `set_global_follow_actions`, `set_note_expression`, `edit_arrangement_automation` → `live_native_editing_preview/apply`.

停止した使い捨ての Set を `Willington Native Editing` という名前で用意します。先頭の 2 トラックはグループ化せず、トラック 1 / スロット 0 にノート ID 1 を含む MIDI クリップを置き、シーン 0 を用意してください。テストは Set を変更して復元します。以下の所有者専用 `willington.json` でプロバイダーを読み込み、明示的に許可された `run_python` セッションから Live のメインスレッドで Python を実行します。パスはローカルの Kumi ソースに置き換えてください。ランナーは 5 種類をテストし、すべて合格した場合だけ読み込んだパッケージの隣に記録を書き、編集の書き込みを無効にして終了します。失敗した実行は以前の記録を無効にします。起動時の自動処理ではなく、明示的な操作手順です。

```json
{"version":1,"followActions":false,"deviceTools":false,"editing":true,"enableWrites":false}
```

ランナーはインストール済みブリッジには含まれません。[Kumi](https://github.com/user1303836/kumi) をクローンし、インストールした Kumi リリースと一致するタグをチェックアウトして、その `daws/ableton/remote-script/native_editing_self_test.py`（1.21.1 までのリリースでは `remote-script/native_editing_self_test.py`）を使用してください。以下の `/absolute/kumi` をチェックアウト先の絶対パスに置き換えます。開発中はリリースタグの代わりに対応する機能ブランチを使用します。

```python
import importlib.util, sys, Live
spec = importlib.util.spec_from_file_location(
    "editing_fixture", "/absolute/kumi/daws/ableton/remote-script/native_editing_self_test.py")
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)
provider = Live._kumi_willington_owner
fixture.run(provider, sys.modules[type(provider.mapper).__module__], song)
```

その後 `/willington` で書き込みを要求すると、記録が再検証されます。4 種類は現在の接続内で状態を確認して HISTORY から復元できます。グループ作成には HISTORY の逆操作がなく、移動した参照を失効させます。グループ化後はトラックを再取得してください。新規 MPE レーンと編集対象の既存レーンは 4096 イベントまでです。Arrangement の挿入は線形ハンドルのみです。低レベルの制限は[ネイティブ API ガイド](WILLINGTON_NATIVE_EDITING.md)を参照してください。
