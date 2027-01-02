# Usage Monitor

Usage Monitor は、Codex・Claude・Antigravity の利用枠を Windows と macOS のデスクトップにまとめて表示する非公式ウィジェットです。アカウントごとに、5時間枠と週間枠の使用率、リセットの日時と残り時間を確認できます。バー上の白い縦線は、その枠の期間のうち今どこまで経過したかを示します。バーが線より右まで伸びていれば、時間の経過より速いペースで使っています。

## ダウンロード

- [Windows x64](https://github.com/zenpou/usage-monitor/releases/latest/download/usage-monitor-windows-x64.zip)
- [macOS 11 以降（試験版、Apple シリコン / Intel 共通）](https://github.com/zenpou/usage-monitor/releases/latest/download/usage-monitor-macos-universal.zip)

ZIP を展開して使います。インストールは不要です。[リリース一覧](https://github.com/zenpou/usage-monitor/releases) には SHA-256 チェックサムもあります。

Windows 版は未署名、macOS 版は Apple の公証を受けていません。macOS では `Usage Monitor.app` を「アプリケーション」フォルダーに移してから開いてください。開けない場合は「システム設定」→「プライバシーとセキュリティ」で「このまま開く」を選びます。

表示を試すだけならログインは不要です。実際の使用率を取得するには、利用するサービスの公式 CLI が必要です。対応バージョンは「取得条件」をご確認ください。

## はじめに

1. Windows は usage-monitor.exe、macOS は Usage Monitor.app を起動します。macOS ではメニューバーにも常駐します。初回は空です。Windows で架空データの表示を試すには、PowerShell から `.\usage-monitor.exe --demo` を実行します。
2. 右クリックでアカウントを追加します。設定ファイルで name を変更できます。id はログイン先の識別に使うため変更しないでください。
3. Codex と Claude は右クリックから各アカウントにログインします。ブラウザーで選択した契約を確認してください。同じ契約を複数回登録すると同じ利用率になります。
4. 最前面表示、背景色、不透明度、角丸は右クリックから変更できます。透明表示には枠なしを使ってください。背景が透明な場合は文字の上で操作します。

## 自動起動

右クリックの「Windows の起動時に自動起動」（macOS は「ログイン時に自動起動」）で切り替えます。既定はオフです。アプリを別の場所に移したときは、一度手動で起動すると登録先も更新されます。

## Alt+Tab でウィンドウを切り替える（Windows）

右クリックで「Alt+Tab とタスクバーに表示」をオンにすると、枠なしのまま Alt+Tab で呼び出せます。「常に最前面」とは独立した設定です。既定はオフで、変更は次回の起動時にも反映されます。非表示にした場合は通知領域のアイコンから再表示できます。

## ウィジェットのサイズ変更

ウィンドウの端をドラッグすると幅または高さが変わり、四隅をドラッグすると両方を変更できます。枠なしでも操作できます。変更したサイズは次回の起動時にも復元されます。

背景が透明で端をつかみにくい場合は、文字の上で右クリックしてサイズを選んでください。右クリックメニューから初期サイズにも戻せます。

## 取得条件

公式 CLI を別途インストールしてください。必要なら環境変数 USAGE_MONITOR_CODEX_EXE、USAGE_MONITOR_CLAUDE_EXE、USAGE_MONITOR_AGY_EXE に信頼できる実行ファイルの絶対パスを設定します。

- Codex は app-server の account/rateLimits/read を使用します。
- Claude Pro / Max は Claude Code 2.1.312 以降の /usage を使用します。ターン数・費用・トークンがゼロと報告された応答だけを採用します。消費が報告された場合は、その版での取得を自動で止め、別の版に更新するまで再実行しません。消費ゼロを確認できない応答（時間切れなど）が3回続いた場合は、そのアカウントの取得を1時間止め、その後も続く場合は6時間、24時間と延ばします。確認できれば自動で元に戻ります。記録は claude-blocked.json です。解除するには、アプリを終了してこのファイルを削除します。将来の課金条件を保証するものではありません。古い版では、タイムゾーンによってリセット時刻を取得できない場合があります。
- Antigravity は agy 1.5.22 以降の usage --json を使用します。自動取得は現在の CLI アカウントのみです。追加分は imports/agy2.json などを外部から用意します。at は取得時点の Unix 秒で、1時間以内のものだけを読みます。

~~~json
{"at":1700000000,"gemini":{"five_hour":{"used":24,"reset":1700003600},"seven_day":{"used":31,"reset":1700086400}},"third":{}}
~~~

端末ごとのログの合計ではなく、各 CLI が返す契約の値を表示します。取得不能は未使用を意味しません。

## 使用率の推移

右クリックの「使用率の推移を表示」で、アカウントごとの5時間枠と週間枠の使用率をグラフで確認できます。期間は24時間・7日・30日から選べます。カーソルを合わせると、その時点の値を表示します。

記録はこの機能がある版を起動してから始まり、それ以前の推移は表示できません。アプリを終了している間や取得に失敗した間は空白になります。記録するのは時刻、アカウントの id、使用率だけで、history.jsonl に90日分を保存します。消すには、アプリを終了してこのファイルを削除します。表示は使用率（%）で、トークン数ではありません。

## 保存先とローカル連携

Windows は %LOCALAPPDATA%\UsageMonitorPublic、macOS は ~/Library/Application Support/UsageMonitor に accounts.json、widget.json、usage.json、history.jsonl と profiles を保存します。profiles は CLI 認証情報を含むことがあります。このディレクトリを共有・コミットしないでください。登録行を消しても認証データは残ります。CLI は各提供元と通信します。

通常は5分間隔。accounts.json の interval_seconds で変更できます。API は既定で無効です。api を true にして再起動すると 127.0.0.1:17842 で待ち受けます。GET /api/v1/usage、/api/v1/accounts、/api/v1/health には Authorization: Bearer <api.key の内容> が必要です。キーをスキンに埋め込まず、Rainmeter では usage.json の読み取りを推奨します。表示名には個人情報を含めないでください。

## Rainmeter で使用率を表示する（Windows）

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

Rust 1.90 以降を使用します。Windows では MSVC ツールチェーン、Visual Studio C++ Build Tools、Windows SDK、macOS では Xcode Command Line Tools が必要です。

~~~powershell
cargo test --locked
cargo build --release --locked
~~~

macOS の配布用アプリは `sh scripts/bundle_macos.sh` で作成します。依存ライブラリを変えたときは `python scripts/third_party_notices.py` で著作権表示を更新してください。

## ライセンス

[NYSL Version 0.9982](LICENSE)（煮るなり焼くなり好きにしろライセンス）です。改変も再配布も商用利用も自由で、許可や連絡は不要です。改変版を公開するときは、ご自分の名前で公開してください。

実行ファイルに組み込まれている依存ライブラリには、それぞれのライセンスが適用されます。実行ファイルを再配布するときは [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) を添えてください。
