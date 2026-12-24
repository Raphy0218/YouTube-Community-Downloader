# YouTube Community Downloader

YouTubeのコミュニティ投稿（投稿タブ）の画像を、チャンネルごとに原寸で一括ダウンロードするWindows GUIアプリです。Rust製（egui）。

A Windows GUI app (Rust / egui) that bulk-downloads original-size images from YouTube community posts, channel by channel.

Designer: Raphy0218, Muse AI
Developer: Muse AI

![Screenshot](docs/screenshot.png)

## ダウンロード / Download

配布ZIP（`YouTube-Community-Downloader-v1.2.0.zip`、GUI/CLI exe・README・LICENSE・locales入り）は、以下のいずれかから入手できます。

The distribution ZIP (`YouTube-Community-Downloader-v1.2.0.zip`, containing the GUI/CLI executables, README, LICENSE, and locales) is available from any of the following:

- GitHub Release: https://github.com/Raphy0218/YouTube-Community-Downloader/releases/tag/v1.2.0
- Hugging Face: https://huggingface.co/Raphy0218/YouTube-Community-Downloader
- Ko-fi: https://ko-fi.com/s/5a23b24449

## 特徴

- チャンネルの最初の投稿まで自動で辿って列挙（continuation token方式、ブラウザのスクロール不要）
- 画像URLのサイズ指定を `=s0` に置換して原寸取得。複数枚投稿・共有投稿にも対応
- 重複排除（画像URL・既存ファイル・SHA-256の3段）で、再実行時は新しい投稿だけ差分取得
- チャンネルごとのフォルダ分け（画像2枚以上の投稿は投稿フォルダ、1枚だけの投稿はチャンネルフォルダ直下）、`posts.csv` / `posts.json` への投稿情報保存
- 登録チャンネルの一括巡回、途中終了・PC再起動後の再開機能
- GUIサムネイル一覧、保存形式の選択（静止画: JPG/PNG/JXL/WebP、アニメーション: GIF/MP4/MOV/WebM）
- 48言語対応（System language自動判定、言語ファイル編集可）、ダーク／ライトテーマ
- 公開投稿はログイン不要。メンバー限定投稿用に任意のCookie欄（メモリ内のみ・保存なし）
- CLI版も同梱

## 使い方

1. `youtube-community-downloader.exe` を起動する
2. チャンネル欄に1行1チャンネルで入力する（`@handle` / チャンネルURL / `UC...`）
3. 保存先を選ぶ（初期値は相対指定の `downloads`、exeのあるフォルダ基準）
4. 「▶ 開始」を押す

JXLと動画形式への変換には ffmpeg（libjxl入り）が必要です。無い場合はオリジナル形式で保存されます。

## 詳細

### 使い方

1. `youtube-community-downloader.exe` を起動する
2. チャンネル欄に、1行に1チャンネルずつ入力する
   - `@handle`
   - `https://www.youtube.com/@handle`（`/posts` や `/community` 付きでも可）
   - `UC...`（チャンネルID）
   - `https://www.youtube.com/channel/UC...` / `/c/名前` / `/user/名前`
3. 保存先フォルダを選ぶ（初期値は相対指定の `downloads` で、
   exeのあるフォルダの下に作られます。絶対パス指定も可能です）
4. 「▶ 開始」を押す

保存先の下にチャンネルごとのフォルダ（`チャンネル名 [チャンネルID]`）が作られ、
画像が保存されます。画像2枚以上の投稿は投稿フォルダ
（`投稿日(推定)_投稿ID/連番_画像ID.拡張子`）に、画像1枚だけの投稿は
投稿フォルダを作らずチャンネルフォルダ直下に
`投稿日(推定)_投稿ID_連番_画像ID.拡張子` で保存されます。
既にあるファイルはスキップされるので、再実行すれば新しい投稿だけ差分取得できます。

### 言語

Settingsタブの「Language」で表示言語を選べます。選択は即時反映され、設定として保存されます
（`%APPDATA%\YouTubeCommunityDownloader\state.json` の `language`）。
セレクタの並びは、一番上が **System language**、次が **日本語 (ja_jp)**、
その下はおおむね総話者数の多い順です（表示名は各言語の自称＋ロケールコード）。

- **System language**（既定）: OSの表示言語に従います。Windowsでは
  GetUserDefaultLocaleName で取得したロケール（例: `ja-JP`, `zh-Hans-CN`,
  `pt-BR`）を対応言語にマッピングします。未対応の言語は English になります。
- 個別指定: 下記48言語から直接選べます。

対応言語（48言語。日本語の次からは総話者数の多い順が目安で、
中国語は簡体字・繁体字を別ロケールとして数えています。
話者数は Ethnologue 等の総話者数（母語＋第二言語）の概数に基づく選定です）:

| ロケール | 言語 | ロケール | 言語 |
|---|---|---|---|
| ja_jp | 日本語 | gu_in | グジャラート語 |
| en_us | English | kn_in | カンナダ語 |
| zh_cn | 简体中文（中国語・簡体字） | th_th | ไทย（タイ語） |
| zh_tw | 繁體中文（中国語・繁体字） | am_et | አማርኛ（アムハラ語） |
| hi_in | हिन्दी（ヒンディー語） | ps_af | پښتو（パシュトー語） |
| es_es | Español（スペイン語） | my_mm | မြန်မာ（ビルマ語） |
| ar_sa | العربية（アラビア語） | ml_in | മലയാളം（マラヤーラム語） |
| fr_fr | Français（フランス語） | or_in | ଓଡ଼ିଆ（オディア語） |
| bn_bd | বাংলা（ベンガル語） | uk_ua | Українська（ウクライナ語） |
| pt_br | Português (Brasil)（ポルトガル語） | su_id | Basa Sunda（スンダ語） |
| ru_ru | Русский（ロシア語） | ms_my | Bahasa Melayu（マレー語） |
| ur_pk | اردو（ウルドゥー語） | pl_pl | Polski（ポーランド語） |
| id_id | Bahasa Indonesia（インドネシア語） | nl_nl | Nederlands（オランダ語） |
| de_de | Deutsch（ドイツ語） | ro_ro | Română（ルーマニア語） |
| mr_in | मराठी（マラーティー語） | el_gr | Ελληνικά（ギリシャ語） |
| te_in | తెలుగు（テルグ語） | cs_cz | Čeština（チェコ語） |
| tr_tr | Türkçe（トルコ語） | hu_hu | Magyar（ハンガリー語） |
| ta_in | தமிழ்（タミル語） | sv_se | Svenska（スウェーデン語） |
| vi_vn | Tiếng Việt（ベトナム語） | he_il | עברית（ヘブライ語） |
| ko_kr | 한국어（韓国語） | da_dk | Dansk（デンマーク語） |
| fa_ir | فارسی（ペルシア語） | fi_fi | Suomi（フィンランド語） |
| ha_ng | Hausa（ハウサ語） | nb_no | Norsk bokmål（ノルウェー語） |
| sw_ke | Kiswahili（スワヒリ語） | fil_ph | Filipino（フィリピノ語） |
| it_it | Italiano（イタリア語） | jv_id | Basa Jawa（ジャワ語） |

言語ファイルは `locales/<ロケール>.json`（キー → 文字列のJSON、例: `ja_jp.json`）です。
全48言語分がアプリにも埋め込まれていますが、
**exeと同じフォルダの `locales\<ロケール>.json` がある場合はそちらが優先**
されるので、文言を編集してカスタマイズできます
（編集後はアプリの再起動、または言語を選び直すと反映されます）。
配布フォルダには編集用の `locales\` 一式を同梱しています。

キーが欠けている・ファイルが壊れている場合は、英語（en_us）→ キー名の順で
フォールバックし、アプリは落ちません。`{path}` のような `{...}` は
実行時に値へ置き換わるプレースホルダなので、編集時も残してください。

翻訳範囲: GUIのラベル・ボタン・タブ・設定項目・ステータス表示と、
CLIのヘルプ／エラーメッセージです。ダウンロード処理中のログ
（数値・ファイル名が埋め込まれる動的なメッセージ）は日本語のまま出る場合があります。

#### フォントと文字整形の制限

日本語は同梱の Noto Sans JP（サブセット）で表示し、それ以外の文字体系は
Windowsのシステムフォント（Segoe UI / Tahoma / Microsoft YaHei・JhengHei /
Malgun Gothic / Nirmala UI / Leelawadee UI / Ebrima / Myanmar Text 等）を
フォールバックとして読み込んで表示します。フォントが見つからない環境では
従来フォントにフォールバックします（表示できない文字は豆腐になります）。

ただしGUIライブラリ（egui）の制約で、複雑な文字整形は完全ではありません。
アラビア文字・ヘブライ文字の右から左への並び（RTL）や文字の接続、
インド系文字の合字・母音記号の結合、タイ語の結合文字などは、
本来の字形・順序と異なる表示になる場合があります。
翻訳ファイル自体の文字列は正しいものが入っています。

CLIでは `--lang system|ja_jp|en_us|zh_cn|...`（全48ロケール対応。
`--lang ko` のような言語コードのみの指定も可）で表示言語を指定できます
（未指定ならGUI設定、それも無ければSystem language）。

### 保存形式（v2で追加）

GUIの「保存形式」で、静止画とアニメーション（GIF・animated WebP・APNG等）で
別々に保存形式を選べます。設定は保存され、次回起動時も引き継がれます。

- 静止画: オリジナル（変換なし、既定）/ JPG / PNG / JXL / WebP
- アニメーション: オリジナル（変換なし、既定）/ GIF / MP4 / MOV / WebM
- 品質スライダー（1-100、既定92）: JPG / WebP / JXL / 動画の品質に反映されます
  （PNGとGIFはロスレス系のため品質は効きません）

変換の仕組み:

- JPG / PNG / WebP（静止画）はアプリ内蔵の変換（純Rust）で、追加ツール不要です。
  透過画像をJPGにする場合は白背景に合成します。WebPはffmpegがある場合は
  品質指定付き、無い場合はロスレス変換になります。
- JXL と MP4 / MOV / WebM、アニメーション→GIF は **ffmpeg** を使います。
  JXLには libjxl エンコーダ入りの ffmpeg が必要です（近年のffmpeg配布物の
  多くに含まれます）。ffmpegは同梱していません（サイズが大きく、配布物の
  ライセンス条件もビルドにより異なるため）。入手方法: https://ffmpeg.org/download.html
  などから取得し、PATHに追加するか、GUIの「ffmpeg」欄でパスを指定してください。
  exeと同じフォルダに `ffmpeg.exe` を置いても自動検出されます。
  GUIに検出状態（バージョン・libjxlの有無）が表示されます。
- ffmpegが無い・変換に失敗した場合は、黙って失敗せず、オリジナル形式で保存して
  ログに警告を出します。後でffmpegを用意して同じ形式で再実行すれば、
  変換済みファイルが改めて作られます。
- 既に希望形式の画像は再エンコードしません（例: JPG画像をJPG指定で保存）。
- 形式を変えて再実行すると、新しい形式のファイルが追加で作られます
  （同一形式・同一画像は二重保存しません）。`posts.csv` / `posts.json` には
  保存パスと `saved_format` 列で形式が記録されます。
- サムネイル一覧では JXL / MP4 / MOV / WebM はプレビューできないため、
  形式ラベルのプレースホルダ表示になります（クリックでフォルダを開きます）。

### 仕様

- 投稿タブを自動で最後（最初の投稿）まで辿ります。
  ブラウザの自動スクロールではなく、YouTube内部API（Innertube）の
  continuation token を辿る方式です（スクロールで読み込まれるのと同じ経路）。
- 画像はサムネイルURLのサイズ指定（例: `=s640-c-fcrop64=...`）を切り落として
  `=s0` に置換し、原寸でダウンロードします。
- 複数枚投稿・共有投稿の画像にも対応します。チャンネルアバター等は拾いません。
- 拡張子は実際の画像形式（JPEG/PNG/GIF/WebP/AVIF/BMP）で付けます。
- 失敗した画像はリトライし、それでも失敗したらログに残して次へ進みます。
- 「投稿上限」を指定すると、途中で列挙を止められます（0 = 最後まで）。

### ログインについて

公開投稿の取得にログインは不要です。そのためパスワード入力欄はありません
（Googleログインをアプリに埋め込むのは安全ではないため）。

メンバー限定投稿など、ログイン状態でしか見えない投稿を取得したい場合のみ、
アカウントタブの「ログイン用Cookie（任意）」欄に、ブラウザでYouTubeに
ログインした状態のCookieヘッダー文字列を貼ってください。
Cookieはメモリ内でのみ使用し、ファイルには保存しません
（アカウント名のメモだけが設定として保存されます）。
「接続テスト」ボタンで、Cookie付きでYouTubeに接続できるか確認できます
（ログインセッションが有効かまでは保証されません）。

### CLI版

`youtube-community-downloader-cli.exe` はコンソール版です。

```
youtube-community-downloader-cli.exe -o downloads @handle1 @handle2
youtube-community-downloader-cli.exe --max-posts 50 UCxxxxxxxx
youtube-community-downloader-cli.exe --image-format jpg --anim-format mp4 --quality 90 @handle
youtube-community-downloader-cli.exe --lang en_us --help
```

形式系フラグ: `--image-format original|jpg|png|jxl|webp`、
`--anim-format original|gif|mp4|mov|webm`、`--quality 1-100`、`--ffmpeg <パス>`。
未指定の項目はGUIで保存した設定を引き継ぎます。
`--resume` はジョブ開始時の形式設定で再開します。

環境変数 `YTCD_COOKIE` でCookieを渡すこともできます。

### 追加機能

- **登録チャンネル**: よく使うチャンネルを登録し、チェックが有効なものを
  「登録チャンネルを一括実行」でまとめて処理できます。登録は保存されます。
- **再開機能**: 処理の進捗（途中だったチャンネル・continuation位置・
  取得済み画像）は自動で保存されます。PCを再起動しても、起動時に
  「続きから再開」ボタンから続きを取得できます。
  状態ファイルは `%APPDATA%\YouTubeCommunityDownloader\state.json` です
  （Cookie等の認証情報は保存しません）。
- **重複排除**: 画像URL・既存ファイル・ファイル内容（SHA-256）の3段で判定し、
  同じ画像を二重保存しません。再実行時は新しい投稿だけ差分取得します。
- **フォルダ分け**: 画像2枚以上の投稿は
  `保存先/チャンネル名 [ID]/投稿日(推定)_投稿ID/連番_画像ID.拡張子` の形で
  投稿ごとに仕分けます。画像1枚だけの投稿は投稿フォルダを作らず、
  チャンネルフォルダ直下に `投稿日(推定)_投稿ID_連番_画像ID.拡張子` で
  保存します。投稿日はYouTubeの相対表記（「3日前」等）からの推定です。
- **投稿情報**: チャンネルフォルダ内に `posts.csv` / `posts.json` を保存します
  （投稿ID・投稿日時テキスト・推定投稿日・投稿URL・元画像URL・原寸URL・
  保存先パス・ダウンロード日時）。再実行しても重複行は増えません。
- **サムネイル一覧**: GUIの「サムネイル一覧」タブでダウンロード済み画像を
  グリッド表示できます。クリックで拡大表示、「フォルダで開く」も可能です。
- **保存先の指定**: フォルダ選択ボタン、フォルダのドラッグ&ドロップ、
  最近使ったフォルダの履歴、「既定」ボタンが使えます。指定先は保存されます。

CLIでも `--all`（登録チャンネル一括）と `--resume`（再開）が使えます。

### 注意・制限

- YouTube側の仕様変更で動かなくなる可能性があります。
- 投稿数が多いチャンネルでは時間がかかります。大量取得時はYouTube側の
  レート制限（429/403）にかかることがあり、その場合は待機してリトライします。
- 削除された投稿・非公開投稿は取得できません。
- アニメーション判定はGIF（複数フレーム）/ animated WebP / APNGに対応します。
  それ以外（静止画）は静止画側の形式で処理されます。
- MP4 / MOV / WebM変換では、コーデック制約のため奇数ピクセルの寸法は
  偶数に切り下げられます。透過は動画形式では保持されません（GIFは保持）。
- ダウンロードした画像の利用は、各権利者の権利・YouTubeの規約の範囲内で行ってください。

## ビルド

```sh
cargo build --release
```

`source` フォルダにRustソース一式があります。
同梱フォントは Noto Sans JP（SIL Open Font License 1.1）のサブセットです。
ソーシャルアイコンは各サービスが掲載用に公式提供している素材で、権利は各社に帰属します
（取得元の詳細は下記「変更履歴」の Github v1 の項を参照）。

## 変更履歴

### v1.2.0の変更点

- GUIを整えました（機能・保存形式・設定ファイル形式は従来どおりです）。
  - 左サイドバーに「登録チャンネル」カテゴリーを分離し、登録件数を
    バッジ表示しました。追加・削除・有効/無効の管理はこの画面で行い、
    メイン画面からも件数確認と一括実行ができます。
  - メイン画面を「①チャンネル入力 → ②保存先と形式」のカード分けにし、
    保存先・保存形式・品質の現在値をメインで確認できるようにしました
    （変更は従来どおりSettings、保存先はドラッグ&ドロップでも指定可）。
  - 下部に固定アクションバーを追加し、開始ボタンを大きくしました。
    再開・キャンセルはその脇にあります。
  - サムネイル一覧をカード表示にし、推定投稿日と投稿内の枚数を
    カード下部に表示しました（クリック拡大・フォルダで開く・
    パスコピーは従来どおり）。
  - Settings／アカウントもカテゴリーごとにカード分けしました。
  - テーマ切替（システム／ダーク／ライト）と赤アクセントは従来どおりです。
- 新規UI文言5キーを48言語すべてに追加しました（全98キー）。
- 移行: 設定・登録チャンネル・未完了ジョブは
  `%APPDATA%\YouTubeCommunityDownloader\state.json` をそのまま引き継げます。

### v1.1.0の変更点

- 画像1枚だけのコミュニティ投稿は、投稿フォルダを作らずチャンネルフォルダ
  直下に `投稿日(推定)_投稿ID_連番_画像ID.拡張子` で保存するようになりました。
  画像2枚以上の投稿は従来どおり投稿フォルダに全画像を保存します。
- 旧版で投稿フォルダ内に保存済みの1枚投稿は、再実行時に既存ファイルとして
  検出され、再ダウンロードされません（ファイルの移動も行いません）。
  `posts.csv` / `posts.json` の保存パスは実際の保存先と一致します。
- バージョン表記をセマンティックバージョニングに切り替えました。
  旧 `Github v1` を v1.0.0 とみなし、本版は **v1.1.0** です
  （表示バージョン・Cargoのversionとも 1.1.0）。
- 移行: 設定・登録チャンネル・重複排除インデックスは
  `%APPDATA%\YouTubeCommunityDownloader\state.json` をそのまま引き継げます。
  exeを置き換える（または新しいフォルダのexeを使う）だけで移行完了です。
  未完了ジョブの再開も可能です（再開分で投稿内の画像総数が分からない画像は、
  従来どおり投稿フォルダに保存されます）。

### Github v1の変更点

- バージョンフォルダの命名を変えました。今後は `Github v1`、`Github v2`、…
  というフォルダ名で納品します（旧 `v1`〜`v7` フォルダはそのまま残ります）。
  本版はその最初の `Github v1` です。
  - 表示バージョン: **Github v1**（ウィンドウタイトル・左サイドナビ）
  - Cargoのversion（semver）: **7.1.0**（旧v7の続きとして採番）
- 左サイドナビの下部（アカウント表示の上）に、邪魔にならない小さな
  ソーシャルアイコンを3つ配置しました。クリックで既定ブラウザで開きます。
  - GitHub: https://github.com/Raphy0218/YouTube-Community-Downloader
  - Hugging Face: https://huggingface.co/Raphy0218/YouTube-Community-Downloader
  - Ko-fi（ドネート）: https://ko-fi.com/raphymain
  アイコンは各サービスがアプリケーション/Webサイト掲載用に公式提供している素材です
  （`source/assets/social-*.png`、256px透過PNGに整えたもの）。
  ホバーでツールチップ（Ko-fiは「Ko-fiで支援」等、48言語対応）が出ます。
  - GitHub: 公式GitHub-Mark素材（https://github-media-downloads.s3.amazonaws.com/GitHub-Mark.zip 、
    ガイドライン https://brand.github.com/foundations/logo ）。
    ライトテーマでは黒、ダークテーマでは白の公式マークを使い分けます。
    GitHubのガイドラインで、プロフィール/プロジェクトへのソーシャルボタンとしての
    利用が認められている範囲で使用しています。
  - Hugging Face: 公式brand-assets（プロジェクト掲載用に配布）の `hf-logo.png`
    （https://huggingface.co/datasets/huggingface/brand-assets 、
    ブランドページ https://huggingface.co/brand ）。
  - Ko-fi: 公式ドネートウィジェット（掲載用ボタン）素材のカップアイコン
    （https://storage.ko-fi.com/cdn/cup-border.png 、
    ブランド素材 https://more.ko-fi.com/brand-assets ）。
    Ko-fiはページ宣伝のためのロゴ・カップ利用を公式に案内しています。
  各ロゴの権利は各社に帰属し、本アプリとの提携・推奨を示すものではありません。
- 初期保存先は相対指定の `downloads` です（特定のPCの絶対パスには依存しません）。
  実行時にexeのあるフォルダ基準で解決されます。「既定」ボタンも `downloads` に戻します。
  旧版で初期値のままだった絶対パス（exe隣の `downloads`）は、起動時に
  相対指定へ自動移行します。自分で指定した保存先は変更されません。
- ダウンロード機能自体はv7と同一です。

### v7の変更点

- 左サイドナビのタブ名「本編」を「メイン」に変更しました
  （画面内の見出しも同様。機能はv6と同一です）。

### v6の変更点

- 画面を左サイドナビで **メイン / Settings / アカウント** の3タブに分けました。
  - **メイン**: 登録チャンネル・直接入力・実行/キャンセル・進捗・
    ログ/サムネイル一覧（ダウンロードの主機能）
  - **Settings**: Language（言語）・テーマ・保存先・保存形式・ffmpeg。
    見出しの「Settings」と言語ラベルの「Language」は全言語で固定英語表示です。
  - **アカウント**: アカウント名（メモ、保存可）・ログイン用Cookie
    （メモリ内のみ・保存しません・マスク表示・クリアボタン）・
    接続テスト・Cookieの取得方法。パスワードは入力させません。
- **ダーク／ライトテーマ**を追加しました（Settingsで
  システム／ダーク／ライトを選択、即時反映・設定保存。既定はダーク）。
  システムはWindowsのアプリテーマ設定に追従します。
- 下部にステータスバーを常設し、どのタブでも実行状態が分かります。
- ダウンロード機能自体はv5と同一です（48言語対応含む）。

#### デザインの参考（日本のソフトウェアの型）

v6の画面構成は、日本の定番ソフトウェアの型を学んで反映しています。

- **左サイドナビ**: 秀丸エディタの動作環境ダイアログ（左ツリー）、
  FastCopyの一般設定（左サイドバー）、Twitter-X-Media-Batch-Downloaderの
  左ナビに倣い、上部タブではなく縦型ナビにしました。
- **グループ枠＋ラベル整列**: CubePDF（一般/文書プロパティ/セキュリティ等の
  タブと枠）、Lhaplusの設定画面に倣い、Settingsとアカウントは
  見出し付きグループ枠に項目をまとめ、ラベルを左に揃えました。
- **入力→実行の一直線**: FastCopy（Source/DestDir→実行）に倣い、
  メインは入力欄のすぐ近くに実行ボタンを置き、実行系だけを赤で強調します。
- **アカウント画面**: Becky! Internet Mail（アカウント通称→個人情報/
  サーバー情報→接続）の型に倣い、アカウント名メモ→Cookie→接続テスト
  の順に置きました。
- **説明文の置き方**: デジタル庁デザインシステムに倣い、説明は
  プレースホルダではなく項目の近くに常時見えるサポートテキストにしました。
- **テーマ配色**: CrystalDiskInfoのDarkテーマとOS追従の考え方、
  Tokyo Night系の柔らかい墨色ダーク、和紙のような生成りライトを参考に、
  純黒・純白を避け、YouTubeの赤は判子のように要所だけに使います。
- **ステータスバー常設**: 秀丸エディタ・Explzh等の定番型です。

## ライセンス

本アプリは **GNU General Public License v3.0 or later（GPL-3.0-or-later）**
で配布されます（全文は `LICENSE` を参照）。Copyright (C) 2026 Raphy0218。

ただし、以下はGPLの対象外で、それぞれの条件に従います。

- 同梱フォント Noto Sans JP（サブセット）: SIL Open Font License 1.1
- GitHub / Hugging Face / Ko-fi の公式ソーシャルアイコン:
  各社の商標・ロゴ素材であり、権利は各社に帰属します
