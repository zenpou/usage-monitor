# Usage Monitor

Usage Monitor は、Codex・Claude・Antigravity の利用枠を Windows デスクトップにまとめて表示する非公式ウィジェットです。アカウントごとに、5時間枠と週間枠の使用率、リセットまでの残り時間を確認できます。

## ダウンロード（Windows x64）

[最新版の ZIP をダウンロード](https://github.com/zenpou/usage-monitor/releases/latest/download/usage-monitor-windows-x64.zip) して展開してください。インストールは不要です。実行ファイルは未署名です。[リリース一覧](https://github.com/zenpou/usage-monitor/releases) には SHA-256 チェックサムもあります。

表示を試すだけならログインは不要です。実際の使用率を取得するには、利用するサービスの公式 CLI が必要です。対応バージョンは「取得条件」をご確認ください。

## はじめに

1. usage-monitor.exe を起動します。初回は空です。架空データで表示を試すには PowerShell から `.\usage-monitor.exe --demo` を実行します。
2. 右クリックでアカウントを追加します。設定ファイルで name を変更できます。id はログイン先の識別に使うため変更しないでください。
3. Codex と Claude は右クリックから各アカウントにログインします。ブラウザーで選択した契約を確認してください。同じ契約を複数回登録すると同じ利用率になります。
4. 最前面表示、背景色、不透明度、角丸は右クリックから変更できます。透明表示には枠なしを使ってください。背景が透明な場合は文字の上で操作します。

## Alt+Tab でウィンドウを切り替える

右クリックで「Alt+Tab とタスクバーに表示」をオンにすると、枠なしのまま Alt+Tab で呼び出せます。「常に最前面」とは独立した設定です。既定はオフで、変更は次回の起動時にも反映されます。非表示にした場合は通知領域のアイコンから再表示できます。

## ウィジェットのサイズ変更

ウィンドウの端をドラッグすると幅または高さが変わり、四隅をドラッグすると両方を変更できます。枠なしでも操作できます。変更したサイズは次回の起動時にも復元されます。

背景が透明で端をつかみにくい場合は、文字の上で右クリックしてサイズを選んでください。右クリックメニューから初期サイズにも戻せます。

## 取得条件

公式 CLI を別途インストールしてください。必要なら環境変数 USAGE_MONITOR_CODEX_EXE、USAGE_MONITOR_CLAUDE_EXE、USAGE_MONITOR_AGY_EXE に信頼できる実行ファイルの絶対パスを設定します。

- Codex は app-server の account/rateLimits/read を使用します。
- Claude Pro / Max は Claude Code 2.1.312 の /usage に限定しています。ターン数・費用・トークンがゼロと報告された応答だけを採用します。将来の課金条件を保証するものではありません。英語の出力形式やタイムゾーンによってリセット時刻を取得できない場合があります。
- Antigravity は agy 1.5.22 以降の usage --json を使用します。自動取得は現在の CLI アカウントのみです。追加分は imports/agy2.json などを外部から用意します。at は取得時点の Unix 秒で、1時間以内のものだけを読みます。

~~~json
{"at":1700000000,"gemini":{"five_hour":{"used":24,"reset":1700003600},"seven_day":{"used":31,"reset":1700086400}},"third":{}}
~~~

端末ごとのログの合計ではなく、各 CLI が返す契約の値を表示します。取得不能は未使用を意味しません。

## 保存先とローカル連携

%LOCALAPPDATA%\UsageMonitorPublic 配下に accounts.json、widget.json、usage.json と profiles を保存します。profiles は CLI 認証情報を含むことがあります。このディレクトリを共有・コミットしないでください。登録行を消しても認証データは残ります。CLI は各提供元と通信します。

通常は5分間隔。accounts.json の interval_seconds で変更できます。API は既定で無効です。api を true にして再起動すると 127.0.0.1:17842 で待ち受けます。GET /api/v1/usage、/api/v1/accounts、/api/v1/health には Authorization: Bearer <api.key の内容> が必要です。キーをスキンに埋め込まず、Rainmeter では usage.json の読み取りを推奨します。表示名には個人情報を含めないでください。

## Rainmeter で使用率を表示する

Rainmeter をお使いの場合は、スキンを設定すると、時計やシステム情報の横にも利用枠を表示できます。Usage Monitor を起動したまま、スキンから `%LOCALAPPDATA%\UsageMonitorPublic\usage.json` を読み取ります。API の有効化や認証情報のコピーは不要です。

以下は最初の Codex アカウントの5時間枠を表示する例です。Rainmeter のスキンフォルダーに `UsageMonitor\UsageMonitor.ini` を作成して以下を保存し、Rainmeter の「すべて再読み込み」後にスキンを読み込んでください。

~~~ini
[Rainmeter]
Update=1000
OnRefreshAction=[!CommandMeasure MeasureUsage "Run"]

[MeasureUsage]
Measure=Plugin
Plugin=RunCommand
Program=powershell.exe
Parameter=-NoProfile -NonInteractive -Command "try { $ErrorActionPreference='Stop'; $rows=Get-Content -LiteralPath (Join-Path $env:LOCALAPPDATA 'UsageMonitorPublic\usage.json') -Raw -Encoding UTF8 | ConvertFrom-Json; $row=$rows | Where-Object { $_.id -eq 'codex' } | Select-Object -First 1; $w=$row.five_hour; $now=[DateTimeOffset]::UtcNow.ToUnixTimeSeconds(); if ($null -eq $w.used -or ($w.reset -and $w.reset -le $now)) { throw 'missing' }; [Console]::Write([string]$w.used+'%') } catch { [Console]::Write('--') }"
State=Hide
OutputType=ANSI
Timeout=5000

[MeasureTimer]
Measure=Calc
Formula=Counter
UpdateDivider=60
OnUpdateAction=[!CommandMeasure MeasureUsage "Run"]

[MeterUsage]
Meter=String
MeasureName=MeasureUsage
Text=Codex 5h   %1
FontSize=14
FontColor=255,255,255
SolidColor=20,28,44,210
Padding=12,6,12,6
AntiAlias=1
~~~

この例は約1分ごとに保存済みの値を読みます。取得できない枠やリセット時刻を過ぎた枠は `--` と表示します。アプリを終了するとファイルの更新も止まります。

- 他のアカウントは `'codex'` を accounts.json の対象の id に変更し、Text も合わせて変更します。
- 週間枠は `$row.five_hour` を `$row.seven_day` に変更します。各枠の used は使用率（%）、reset はリセット予定時刻（Unix 秒）です。
- Antigravity は同じ id に複数の行があるため、条件を `$_.id -eq 'agy' -and $_.group -eq 'gemini'` などに変更します。Claude/GPT 枠の group は `third` です。

## ビルド

Rust 1.90 以降の MSVC ツールチェーン、Visual Studio C++ Build Tools、Windows SDK を使用します。

~~~powershell
cargo test --locked
cargo build --release --locked
~~~

配布前にビルドパスの埋め込み、アイコンと依存ライブラリの権利・配布条件を確認してください。macOS 版は未実装です。
