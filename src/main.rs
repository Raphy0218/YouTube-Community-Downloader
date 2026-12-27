//! GUI版エントリポイント。
//! 引数が渡された場合はCLIとして動作する（出力はコンソール版exe推奨）。

#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

use eframe::egui;
use youtube_community_downloader::format::{
    ffmpeg_has_libjxl, ffmpeg_version, resolve_ffmpeg, AnimFormat, ImageFormat,
};
use youtube_community_downloader::i18n::{locale_info, LanguageSetting, Translations};
use youtube_community_downloader::job::{resume_job, run_job, unfinished_job_info};
use youtube_community_downloader::state::{
    load_state, load_state_with_report, save_state, save_state_allow_empty_channels, state_path,
    RegisteredChannel, Settings, ThemeSetting,
};
use youtube_community_downloader::{
    normalize_output_setting, resolve_output_dir, ChannelProfile, Event, JobConfig, Stats,
    DEFAULT_OUTPUT_DIR,
};

/// 起動トラブル調査用ログ（%TEMP%\ycd-gui.log）。通常動作には影響しない。
fn startup_log(msg: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("ycd-gui.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{} {msg}", chrono::Local::now().to_rfc3339());
    }
}

fn main() -> eframe::Result<()> {
    startup_log("main start");
    std::panic::set_hook(Box::new(|info| {
        startup_log(&format!("panic: {info}"));
    }));
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        std::process::exit(youtube_community_downloader::cli::run(&args));
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([880.0, 780.0])
            .with_min_inner_size([640.0, 560.0])
            .with_title(concat!(
                "YouTube Community Downloader v",
                env!("CARGO_PKG_VERSION")
            ))
            .with_icon(app_icon()),
        ..Default::default()
    };
    startup_log("run_native call");
    let result = eframe::run_native(
        concat!("YouTube Community Downloader v", env!("CARGO_PKG_VERSION")),
        options,
        Box::new(|cc| {
            startup_log("creator called");
            let app = App::new(&cc.egui_ctx);
            startup_log("fonts done");
            startup_log("app created");
            Ok(Box::new(app))
        }),
    );
    startup_log(&format!("run_native returned: {result:?}"));
    result
}

/// ウィンドウ／タスクバー用アイコン（assets/icon.png を256px化したもの）。
fn app_icon() -> Arc<egui::IconData> {
    let img = image::load_from_memory(include_bytes!("../assets/icon-256.png"))
        .expect("同梱アイコンPNGの読み込みに失敗")
        .to_rgba8();
    let (width, height) = img.dimensions();
    Arc::new(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

/// フォントを登録する。
///
/// 表示言語に合ったフォントを最優先にする。日本語表示では游ゴシックを
/// 先頭に置き、日本語も英数字・記号も同じフォントで描く
/// （同梱 Noto Sans JP サブセットは日本語のみで英数字が無く、
/// 英数字だけ別フォントになってベースラインや大きさがずれて見えた）。
/// 中国語・韓国語・アラビア語・インド系・タイ語等も、それぞれの
/// システムフォントを先頭にして混在文を揃える。残りはフォールバック
/// として後ろに並べ、他言語のチャンネル名等も豆腐にならないようにする。
/// 読めないフォントは黙って飛ばし、従来フォントで表示する（落ちない）。
fn setup_fonts(ctx: &egui::Context, locale: &str) {
    use std::sync::OnceLock;
    static BASE: OnceLock<egui::FontDefinitions> = OnceLock::new();
    let mut fonts = BASE
        .get_or_init(|| {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "noto-jp".to_string(),
                egui::FontData::from_static(include_bytes!("../assets/NotoSansJP-subset.otf"))
                    .into(),
            );
            for (name, file) in SYSTEM_FALLBACK_FONTS {
                if let Some(data) = load_system_font(file) {
                    fonts
                        .font_data
                        .insert(name.to_string(), egui::FontData::from_owned(data).into());
                    startup_log(&format!("font loaded: {file}"));
                } else {
                    startup_log(&format!("font not found (skip): {file}"));
                }
            }
            fonts
        })
        .clone();

    // 読み込み済みフォントの既定順（フォールバック列）
    let mut chain: Vec<String> = vec!["noto-jp".to_string()];
    for (name, _) in SYSTEM_FALLBACK_FONTS {
        if fonts.font_data.contains_key(*name) {
            chain.push(name.to_string());
        }
    }
    // 表示言語の主フォントを先頭へ
    let primary: &[&str] = match locale {
        "ja_jp" => &["yu-gothic", "meiryo", "noto-jp"],
        "zh_cn" => &["ms-yahei", "yu-gothic", "noto-jp"],
        "zh_tw" => &["ms-jhenghei", "yu-gothic", "noto-jp"],
        "ko_kr" => &["malgun-gothic", "yu-gothic", "noto-jp"],
        "ar_sa" | "fa_ir" | "ps_af" | "ur_pk" => &["tahoma", "segoe-ui", "yu-gothic", "noto-jp"],
        "he_il" => &["segoe-ui", "arial", "yu-gothic", "noto-jp"],
        "hi_in" | "mr_in" | "bn_bd" | "gu_in" | "kn_in" | "ml_in" | "or_in" | "ta_in" | "te_in" => {
            &["nirmala-ui", "segoe-ui", "yu-gothic", "noto-jp"]
        }
        "th_th" => &[
            "leelawadee-ui",
            "tahoma",
            "segoe-ui",
            "yu-gothic",
            "noto-jp",
        ],
        "my_mm" => &["myanmar-text", "segoe-ui", "yu-gothic", "noto-jp"],
        "am_et" => &["ebrima", "segoe-ui", "yu-gothic", "noto-jp"],
        _ => &["segoe-ui", "yu-gothic", "noto-jp"],
    };
    let mut ordered: Vec<String> = Vec::new();
    for name in primary {
        if chain.iter().any(|c| c == name) && !ordered.iter().any(|o| o == name) {
            ordered.push(name.to_string());
        }
    }
    for name in &chain {
        if !ordered.contains(name) {
            ordered.push(name.clone());
        }
    }
    startup_log(&format!(
        "font priority ({locale}): {}",
        ordered.join(" > ")
    ));

    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        let list = fonts.families.entry(family).or_default();
        // 既定フォントの前に、言語別に並べ替えた列を差し込む
        for (i, name) in ordered.iter().enumerate() {
            list.insert(i, name.clone());
        }
    }
    ctx.set_fonts(fonts);
}

/// Windowsシステムフォントの候補（登録名, ファイル名）。
/// TTCは先頭フェイス（通常Regular）を使う。
const SYSTEM_FALLBACK_FONTS: &[(&str, &str)] = &[
    ("yu-gothic", "YuGothM.ttc"), // 日本語＋英数字（日本語表示の主フォント）
    ("meiryo", "meiryo.ttc"),     // 日本語の予備
    ("segoe-ui", "segoeui.ttf"),  // ラテン・キリル・ギリシャ・ヘブライ・アラビア等
    ("tahoma", "tahoma.ttf"),     // アラビア・タイ等の補助
    ("arial", "arial.ttf"),       // ラテン・キリル・ギリシャ・ヘブライ・アラビア
    ("ms-yahei", "msyh.ttc"),     // 中国語（簡体字）
    ("ms-jhenghei", "msjh.ttc"),  // 中国語（繁体字）
    ("malgun-gothic", "malgun.ttf"), // 韓国語
    ("nirmala-ui", "Nirmala.ttc"), // デーヴァナーガリー・ベンガル・タミル・テルグ・
    // カンナダ・マラヤーラム・グジャラート・オディア等インド系
    ("leelawadee-ui", "LeelawUI.ttf"), // タイ語
    ("ebrima", "ebrima.ttf"),          // エチオピア文字（アムハラ語）等
    ("myanmar-text", "mmrtext.ttf"),   // ミャンマー語
    ("javanese-text", "javatext.ttf"), // ジャワ文字
    ("tai-le", "taile.ttf"),           // タイ・ルー文字
    ("gadugi", "gadugi.ttf"),          // チェロキー・カナダ先住民文字
    ("sylfaen", "sylfaen.ttf"),        // アルメニア・ジョージア文字
];

/// システムフォントファイルを読む。Windowsでは %WINDIR%\Fonts を探す。
/// 見つからなければ None（呼び出し側でフォールバック）。
fn load_system_font(file_name: &str) -> Option<Vec<u8>> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(windir) = std::env::var("WINDIR") {
        candidates.push(PathBuf::from(windir).join("Fonts").join(file_name));
    }
    candidates.push(PathBuf::from(r"C:\Windows\Fonts").join(file_name));
    // 非Windows（開発・テスト用）の一般的な置き場
    candidates.push(PathBuf::from("/usr/share/fonts").join(file_name));
    for path in candidates {
        if let Ok(data) = std::fs::read(&path) {
            if !data.is_empty() {
                return Some(data);
            }
        }
    }
    None
}

#[derive(PartialEq, Clone, Copy)]
enum View {
    Log,
    Thumbs,
}

/// トップレベルのタブ（v6、v1.2.0で登録チャンネルを分離）。
/// 左サイドナビで切り替える。
#[derive(PartialEq, Clone, Copy)]
enum MainTab {
    /// メイン（ダウンロードの主機能）
    Main,
    /// 登録チャンネル（追加・削除・有効/無効・一括巡回）
    Channels,
    /// Settings（言語・テーマ・保存先・保存形式）
    Settings,
    /// アカウント（アカウント名メモ・Cookie・接続テスト）
    Account,
}

struct App {
    settings: Settings,
    i18n: Translations,
    channels_text: String,
    new_channel: String,
    cookie: String,
    show_cookie: bool,
    running: bool,
    cancel: Arc<AtomicBool>,
    receiver: Option<mpsc::Receiver<Event>>,
    stats: Stats,
    log: String,
    /// ステータス表示（言語切替に追従させるためキーで保持。rawがあれば優先）
    status_key: &'static str,
    status_args: Vec<(&'static str, String)>,
    status_raw: Option<String>,
    unfinished: Option<(String, usize)>,
    view: View,
    tab: MainTab,
    /// OSがダークを好むか（Systemテーマ用、起動時に判定）
    system_dark: bool,
    /// 適用済みテーマ（true=ダーク）。変わったときだけVisualsを差し替える
    applied_dark: Option<bool>,
    /// アカウントタブの接続テスト結果受信
    test_receiver: Option<mpsc::Receiver<Result<bool, String>>>,
    test_message: Option<String>,
    /// ffmpeg検出結果（表示文は言語に応じて組み立てる）
    ffmpeg_info: Option<(PathBuf, String, bool)>,
    // サムネイル一覧
    thumb_files: Vec<PathBuf>,
    /// 親フォルダごとの画像数（サムネイルカードの枚数表示用）
    thumb_counts: HashMap<PathBuf, usize>,
    thumb_textures: HashMap<PathBuf, egui::TextureHandle>,
    thumb_order: VecDeque<PathBuf>,
    thumb_failed: HashSet<PathBuf>,
    preview: Option<(PathBuf, egui::TextureHandle)>,
    /// ソーシャルアイコン（GitHub黒 / GitHub白 / Hugging Face / Ko-fi）のテクスチャ
    social_textures: Option<[egui::TextureHandle; 4]>,
    /// 登録チャンネルのアイコン／ヘッダー画像テクスチャ（URLキー、v1.3.0）
    channel_textures: HashMap<String, egui::TextureHandle>,
    channel_texture_order: VecDeque<String>,
    channel_texture_failed: HashSet<String>,
    channel_image_inflight: HashSet<String>,
    channel_image_receiver: Option<mpsc::Receiver<(String, Option<egui::ColorImage>)>>,
    channel_image_sender: Option<mpsc::Sender<(String, Option<egui::ColorImage>)>>,
    /// 登録チャンネル情報の補完取得（v1.3.0）
    profile_receiver: Option<mpsc::Receiver<(String, Result<ChannelProfile, String>)>>,
    profile_sender: Option<mpsc::Sender<(String, Result<ChannelProfile, String>)>>,
    profile_fetching: HashSet<String>,
    profile_attempted: HashSet<String>,
}

impl App {
    fn new(ctx: &egui::Context) -> Self {
        let loaded = load_state_with_report();
        let recovery_notice = loaded.notice.clone();
        let state = loaded.state;
        let mut settings = state.settings;
        settings.formats = settings.formats.clone().normalized();
        settings.parallel_downloads =
            youtube_community_downloader::state::normalize_parallel_downloads(
                settings.parallel_downloads,
            );
        // 初期保存先は相対指定 "downloads"（実行時にexeフォルダ基準で解決）。
        // 旧版の初期値（exe隣 downloads の絶対パス）だけ相対指定へ移行し、
        // ユーザーが指定した保存先はそのまま使う。
        settings.output_dir = normalize_output_setting(&settings.output_dir);
        settings.recent_output_dirs = settings
            .recent_output_dirs
            .iter()
            .map(|d| normalize_output_setting(d))
            .collect();
        settings.recent_output_dirs.dedup();
        let unfinished = unfinished_job_info();
        let i18n = Translations::load(settings.language);
        setup_fonts(ctx, i18n.locale());
        let mut app = Self {
            settings,
            i18n,
            channels_text: String::new(),
            new_channel: String::new(),
            cookie: String::new(),
            show_cookie: false,
            running: false,
            cancel: Arc::new(AtomicBool::new(false)),
            receiver: None,
            stats: Stats::default(),
            log: String::new(),
            status_key: "status.initial",
            status_args: Vec::new(),
            status_raw: None,
            unfinished,
            view: View::Log,
            tab: MainTab::Main,
            system_dark: system_prefers_dark(),
            applied_dark: None,
            test_receiver: None,
            test_message: None,
            ffmpeg_info: None,
            thumb_files: Vec::new(),
            thumb_counts: HashMap::new(),
            thumb_textures: HashMap::new(),
            thumb_order: VecDeque::new(),
            thumb_failed: HashSet::new(),
            preview: None,
            social_textures: None,
            channel_textures: HashMap::new(),
            channel_texture_order: VecDeque::new(),
            channel_texture_failed: HashSet::new(),
            channel_image_inflight: HashSet::new(),
            channel_image_receiver: None,
            channel_image_sender: None,
            profile_receiver: None,
            profile_sender: None,
            profile_fetching: HashSet::new(),
            profile_attempted: HashSet::new(),
        };
        if let Some(notice) = recovery_notice {
            app.log.push_str(&notice);
            app.log.push('\n');
            app.status_raw = Some(notice);
        }
        app.refresh_ffmpeg_status();
        app.refresh_thumbs();
        app
    }

    fn refresh_ffmpeg_status(&mut self) {
        self.ffmpeg_info = resolve_ffmpeg(&self.settings.formats.ffmpeg_path).map(|path| {
            let version = ffmpeg_version(&path).unwrap_or_else(|| "ffmpeg".to_string());
            let jxl = ffmpeg_has_libjxl(&path);
            (path, version, jxl)
        });
    }

    fn ffmpeg_status_text(&self) -> String {
        match &self.ffmpeg_info {
            Some((path, version, jxl)) => self.i18n.tf(
                "ffmpeg.detected",
                &[
                    ("path", path.display().to_string()),
                    ("version", version.clone()),
                    (
                        "jxl",
                        self.i18n.t(if *jxl {
                            "ffmpeg.jxl_yes"
                        } else {
                            "ffmpeg.jxl_no"
                        }),
                    ),
                ],
            ),
            None => self.i18n.t("ffmpeg.not_found"),
        }
    }

    fn set_status(&mut self, key: &'static str) {
        self.status_key = key;
        self.status_args = Vec::new();
        self.status_raw = None;
    }

    fn status_text(&self) -> String {
        match &self.status_raw {
            Some(raw) => raw.clone(),
            None => self.i18n.tf(self.status_key, &self.status_args),
        }
    }

    /// 言語設定を変更して即時反映する（設定は保存）。
    fn apply_language(&mut self, ctx: &egui::Context, setting: LanguageSetting) {
        self.settings.language = setting;
        self.i18n = Translations::load(setting);
        setup_fonts(ctx, self.i18n.locale());
        self.persist_settings();
    }

    /// 設定を保存する（実行中はワーカースレッドと競合するため保存しない）。
    /// 保存に失敗した場合はログとステータスに表示する（黙って消えない）。
    fn persist_settings(&mut self) {
        self.persist_settings_inner(false);
    }

    /// 登録チャンネルの明示的な削除を保存する（全削除で空になる場合も許可）。
    fn persist_settings_after_delete(&mut self) {
        self.persist_settings_inner(true);
    }

    fn persist_settings_inner(&mut self, allow_empty_channels: bool) {
        if self.running {
            return;
        }
        let mut state = load_state();
        state.settings = self.settings.clone();
        let result = if allow_empty_channels {
            save_state_allow_empty_channels(&state)
        } else {
            save_state(&state)
        };
        if let Err(e) = result {
            let msg = format!("設定の保存に失敗: {e}");
            self.log.push_str(&msg);
            self.log.push('\n');
            self.status_raw = Some(msg);
        }
    }

    fn note_recent_output(&mut self) {
        let dir = self.settings.output_dir.trim().to_string();
        if dir.is_empty() {
            return;
        }
        self.settings.recent_output_dirs.retain(|d| d != &dir);
        self.settings.recent_output_dirs.insert(0, dir);
        self.settings.recent_output_dirs.truncate(5);
    }

    fn spawn_worker<F>(&mut self, work: F)
    where
        F: FnOnce(Option<&str>, &AtomicBool, &dyn Fn(Event)) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<Event>();
        self.receiver = Some(rx);
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel);
        let cookie = if self.cookie.trim().is_empty() {
            None
        } else {
            Some(self.cookie.trim().to_string())
        };
        self.running = true;
        self.stats = Stats::default();
        self.set_status("status.running");
        std::thread::spawn(move || {
            work(cookie.as_deref(), &cancel, &|event| {
                let _ = tx.send(event);
            });
        });
    }

    fn start_channels(&mut self, channels: Vec<String>) {
        if channels.is_empty() {
            self.set_status("status.no_channels");
            return;
        }
        self.note_recent_output();
        self.persist_settings();
        let config = JobConfig {
            channels,
            output_dir: PathBuf::from(self.settings.output_dir.trim()),
            cookie: None, // spawn_worker側で渡す
            max_posts: self.settings.max_posts,
            formats: self.settings.formats.clone(),
            parallel_downloads: self.settings.parallel_downloads,
        };
        self.spawn_worker(move |cookie, cancel, emit| {
            let mut config = config;
            config.cookie = cookie.map(str::to_string);
            run_job(&config, cancel, emit);
        });
    }

    /// メインの入力欄のチャンネルを実行する（アクションバー用）。
    /// 入力されたチャンネルは登録チャンネルにも追加され、実行時に
    /// ユーザー名・表示名・ID・アイコン・ヘッダーが取得される（v1.3.0）。
    fn start_input_channels(&mut self) {
        let channels: Vec<String> = self
            .channels_text
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        for input in &channels {
            if !self.settings.channels.iter().any(|c| {
                youtube_community_downloader::urlx::channel_input_key(&c.input)
                    == youtube_community_downloader::urlx::channel_input_key(input)
            }) {
                self.settings
                    .channels
                    .push(RegisteredChannel::new(input.clone()));
            }
        }
        self.start_channels(channels);
    }

    /// 有効な登録チャンネルを一括実行する（アクションバー用）。
    fn start_registered_channels(&mut self) {
        let channels: Vec<String> = self
            .settings
            .channels
            .iter()
            .filter(|c| c.enabled)
            .map(|c| c.input.clone())
            .collect();
        self.start_channels(channels);
    }

    fn start_resume(&mut self) {
        self.spawn_worker(|cookie, cancel, emit| {
            resume_job(cookie, None, cancel, emit);
        });
    }

    fn discard_unfinished(&mut self) {
        let mut state = load_state();
        state.job = None;
        let _ = save_state(&state);
        self.unfinished = None;
        self.set_status("status.discarded");
    }

    fn poll_events(&mut self) {
        let Some(rx) = self.receiver.take() else {
            return;
        };
        loop {
            match rx.try_recv() {
                Ok(Event::Log(msg)) => {
                    self.log.push_str(&msg);
                    self.log.push('\n');
                    if self.log.len() > 200_000 {
                        let cut = self.log.len() - 150_000;
                        let cut = (cut..self.log.len())
                            .find(|&i| self.log.is_char_boundary(i))
                            .unwrap_or(self.log.len());
                        self.log.drain(..cut);
                    }
                }
                Ok(Event::Progress(stats)) => self.stats = stats,
                Ok(Event::ChannelProfile(profile)) => {
                    self.apply_channel_profile(&profile);
                }
                Ok(Event::Finished { message, .. }) => {
                    self.running = false;
                    self.status_raw = Some(message.clone());
                    self.log.push_str(&message);
                    self.log.push('\n');
                    self.unfinished = unfinished_job_info();
                    self.refresh_thumbs();
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.running = false;
                    return;
                }
            }
        }
        self.receiver = Some(rx);
    }

    fn refresh_thumbs(&mut self) {
        let dir = resolve_output_dir(Path::new(self.settings.output_dir.trim()));
        let mut files = Vec::new();
        collect_images(&dir, &mut files, 0);
        files.sort();
        self.thumb_counts.clear();
        for file in &files {
            if let Some(parent) = file.parent() {
                *self.thumb_counts.entry(parent.to_path_buf()).or_insert(0) += 1;
            }
        }
        self.thumb_files = files;
    }

    fn load_thumb(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::TextureHandle> {
        if let Some(tex) = self.thumb_textures.get(path) {
            return Some(tex.clone());
        }
        if self.thumb_failed.contains(path) {
            return None;
        }
        match load_texture(ctx, path, 220) {
            Some(tex) => {
                self.thumb_textures.insert(path.to_path_buf(), tex.clone());
                self.thumb_order.push_back(path.to_path_buf());
                // メモリ上限: 古いテクスチャから解放
                while self.thumb_textures.len() > 240 {
                    if let Some(old) = self.thumb_order.pop_front() {
                        if old != path {
                            self.thumb_textures.remove(&old);
                        }
                    } else {
                        break;
                    }
                }
                Some(tex)
            }
            None => {
                self.thumb_failed.insert(path.to_path_buf());
                None
            }
        }
    }
    /// 取得したプロフィールを登録チャンネルへ反映する（v1.3.0）。
    fn apply_channel_profile(&mut self, profile: &ChannelProfile) {
        let pos = self.settings.channels.iter().position(|c| {
            youtube_community_downloader::urlx::channel_input_key(&c.input)
                == youtube_community_downloader::urlx::channel_input_key(&profile.input)
                || (!profile.channel_id.is_empty() && c.channel_id == profile.channel_id)
                || (!profile.handle.is_empty()
                    && youtube_community_downloader::urlx::handle_key(&c.handle)
                        == youtube_community_downloader::urlx::handle_key(&profile.handle))
        });
        match pos {
            Some(i) => self.settings.channels[i].apply_profile(profile),
            None => {
                let mut channel = RegisteredChannel::new(profile.input.clone());
                channel.apply_profile(profile);
                self.settings.channels.push(channel);
            }
        }
    }

    /// プロフィール未取得の登録チャンネルの補完取得を開始する（v1.3.0）。
    /// 失敗しても既存表示のまま壊さず、同じ入力では再試行しない
    /// （次回ダウンロード／一括実行時にジョブ側でも補完される）。
    fn request_profile_fetch(&mut self, input: &str) {
        if self.profile_fetching.contains(input) || self.profile_attempted.contains(input) {
            return;
        }
        if self.profile_sender.is_none() {
            let (tx, rx) = mpsc::channel();
            self.profile_sender = Some(tx);
            self.profile_receiver = Some(rx);
        }
        let Some(tx) = self.profile_sender.clone() else {
            return;
        };
        self.profile_fetching.insert(input.to_string());
        self.profile_attempted.insert(input.to_string());
        let input = input.to_string();
        let cookie = if self.cookie.trim().is_empty() {
            None
        } else {
            Some(self.cookie.trim().to_string())
        };
        std::thread::spawn(move || {
            let result = youtube_community_downloader::youtube::fetch_channel_profile(
                &input,
                cookie.as_deref(),
            );
            let _ = tx.send((input, result));
        });
    }

    fn poll_profiles(&mut self) {
        let Some(rx) = self.profile_receiver.take() else {
            return;
        };
        let mut changed = false;
        loop {
            match rx.try_recv() {
                Ok((input, result)) => {
                    self.profile_fetching.remove(&input);
                    if let Ok(profile) = result {
                        self.apply_channel_profile(&profile);
                        changed = true;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.profile_sender = None;
                    break;
                }
            }
        }
        self.profile_receiver = Some(rx);
        if changed {
            self.persist_settings();
        }
    }

    /// アイコン／ヘッダー画像のテクスチャを返す。未取得なら
    /// バックグラウンドで取得を開始して None（プレースホルダ表示）。
    fn channel_texture(
        &mut self,
        ctx: &egui::Context,
        url: &str,
        max_dim: u32,
    ) -> Option<egui::TextureHandle> {
        if url.is_empty() {
            return None;
        }
        if let Some(tex) = self.channel_textures.get(url) {
            return Some(tex.clone());
        }
        if self.channel_texture_failed.contains(url) || self.channel_image_inflight.contains(url) {
            return None;
        }
        // 同時取得は最大8件まで（ブロックが大量でも一気に叩かない）
        if self.channel_image_inflight.len() >= 8 {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
            return None;
        }
        if self.channel_image_sender.is_none() {
            let (tx, rx) = mpsc::channel();
            self.channel_image_sender = Some(tx);
            self.channel_image_receiver = Some(rx);
        }
        let tx = self.channel_image_sender.clone()?;
        self.channel_image_inflight.insert(url.to_string());
        let url = url.to_string();
        std::thread::spawn(move || {
            let image = (|| -> Option<egui::ColorImage> {
                let client = youtube_community_downloader::youtube::build_client().ok()?;
                let bytes = client
                    .get(&url)
                    .send()
                    .ok()?
                    .error_for_status()
                    .ok()?
                    .bytes()
                    .ok()?;
                let img = image::load_from_memory(&bytes).ok()?;
                let thumb = img.thumbnail(max_dim, max_dim).to_rgba8();
                let size = [thumb.width() as usize, thumb.height() as usize];
                Some(egui::ColorImage::from_rgba_unmultiplied(
                    size,
                    thumb.as_raw(),
                ))
            })();
            let _ = tx.send((url, image));
        });
        None
    }

    fn poll_channel_images(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.channel_image_receiver.take() else {
            return;
        };
        loop {
            match rx.try_recv() {
                Ok((url, image)) => {
                    self.channel_image_inflight.remove(&url);
                    match image {
                        Some(color) => {
                            let tex = ctx.load_texture(
                                format!("channel:{url}"),
                                color,
                                egui::TextureOptions::LINEAR,
                            );
                            self.channel_textures.insert(url.clone(), tex);
                            self.channel_texture_order.push_back(url);
                            while self.channel_textures.len() > 240 {
                                if let Some(old) = self.channel_texture_order.pop_front() {
                                    self.channel_textures.remove(&old);
                                } else {
                                    break;
                                }
                            }
                        }
                        None => {
                            self.channel_texture_failed.insert(url);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.channel_image_sender = None;
                    break;
                }
            }
        }
        self.channel_image_receiver = Some(rx);
    }
}

fn collect_images(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 4 || out.len() > 20_000 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_images(&path, out, depth + 1);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "jpg"
                        | "jpeg"
                        | "png"
                        | "gif"
                        | "webp"
                        | "bmp"
                        | "jxl"
                        | "mp4"
                        | "mov"
                        | "webm"
                        | "avif"
                )
            })
            .unwrap_or(false)
        {
            out.push(path);
        }
    }
}

/// GUIでサムネイル表示できる形式か（jxl/mp4/mov/webmはプレースホルダ表示）。
fn is_displayable(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp"
            )
        })
        .unwrap_or(false)
}

fn load_texture(ctx: &egui::Context, path: &Path, max_dim: u32) -> Option<egui::TextureHandle> {
    let img = image::open(path).ok()?;
    let thumb = img.thumbnail(max_dim, max_dim).to_rgba8();
    let size = [thumb.width() as usize, thumb.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, thumb.as_raw());
    Some(ctx.load_texture(path.to_string_lossy(), color, egui::TextureOptions::LINEAR))
}

fn open_in_folder(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(parent) = path.parent() {
            let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
        }
    }
}

/// ソーシャルリンク先（Github v1で追加）。
const GITHUB_URL: &str = "https://github.com/Raphy0218/YouTube-Community-Downloader";
const HUGGINGFACE_URL: &str = "https://huggingface.co/Raphy0218/YouTube-Community-Downloader";
const KOFI_URL: &str = "https://ko-fi.com/raphymain";

/// ソーシャルアイコンのテクスチャを読み込む（各公式ブランド素材）。
/// GitHubは公式ガイドラインに従い、ライトテーマでは黒、ダークテーマでは白を使う。
fn load_social_textures(ctx: &egui::Context) -> [egui::TextureHandle; 4] {
    let load = |name: &str, bytes: &[u8]| {
        let img = image::load_from_memory(bytes)
            .expect("同梱ソーシャルアイコンPNGの読み込みに失敗")
            .to_rgba8();
        let (w, h) = img.dimensions();
        let color = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &img);
        ctx.load_texture(name, color, egui::TextureOptions::LINEAR)
    };
    [
        load(
            "social-github",
            include_bytes!("../assets/social-github.png"),
        ),
        load(
            "social-github-white",
            include_bytes!("../assets/social-github-white.png"),
        ),
        load(
            "social-huggingface",
            include_bytes!("../assets/social-huggingface.png"),
        ),
        load("social-kofi", include_bytes!("../assets/social-kofi.png")),
    ]
}

/// URLを既定ブラウザで開く。
fn open_url(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

/// OSのテーマ設定がダークかどうか（Systemテーマ用）。
/// Windowsではレジストリの AppsUseLightTheme を読む。判定できなければダーク。
fn system_prefers_dark() -> bool {
    #[cfg(target_os = "windows")]
    {
        let out = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "AppsUseLightTheme",
            ])
            .output();
        if let Ok(out) = out {
            let text = String::from_utf8_lossy(&out.stdout);
            // "AppsUseLightTheme    REG_DWORD    0x0" ならダーク、0x1 ならライト
            if text.contains("0x1") {
                return false;
            }
            if text.contains("0x0") {
                return true;
            }
        }
        true
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

/// v6テーマのVisuals。
/// 日本の定番ユーティリティ（CrystalDiskInfoのDarkテーマ等）に倣い、
/// 純黒ではなく目に柔らかい墨色のダークと、和紙のような生成りのライトにし、
/// アクセントはYouTubeの赤を判子のように要所だけに使う。
fn theme_visuals(dark: bool) -> egui::Visuals {
    use egui::Color32;
    let accent = Color32::from_rgb(200, 30, 30);
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    if dark {
        v.panel_fill = Color32::from_rgb(23, 24, 29);
        v.window_fill = Color32::from_rgb(30, 31, 38);
        v.faint_bg_color = Color32::from_rgb(35, 36, 44);
        v.extreme_bg_color = Color32::from_rgb(16, 17, 22);
        v.code_bg_color = Color32::from_rgb(16, 17, 22);
        v.hyperlink_color = Color32::from_rgb(255, 107, 94);
        v.warn_fg_color = Color32::from_rgb(240, 180, 80);
        v.error_fg_color = Color32::from_rgb(255, 122, 114);
        let text = Color32::from_rgb(232, 230, 227);
        let muted = Color32::from_rgb(168, 166, 172);
        v.widgets.noninteractive.bg_fill = Color32::from_rgb(35, 36, 44);
        v.widgets.noninteractive.weak_bg_fill = Color32::from_rgb(35, 36, 44);
        v.widgets.noninteractive.fg_stroke.color = text;
        v.widgets.noninteractive.bg_stroke.color = Color32::from_rgb(58, 59, 70);
        v.widgets.inactive.bg_fill = Color32::from_rgb(43, 44, 54);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(43, 44, 54);
        v.widgets.inactive.fg_stroke.color = text;
        v.widgets.inactive.bg_stroke.color = Color32::from_rgb(66, 67, 80);
        v.widgets.hovered.bg_fill = Color32::from_rgb(54, 55, 68);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(54, 55, 68);
        v.widgets.hovered.fg_stroke.color = Color32::WHITE;
        v.widgets.hovered.bg_stroke.color = Color32::from_rgb(92, 93, 110);
        v.widgets.active.bg_fill = accent;
        v.widgets.active.weak_bg_fill = accent;
        v.widgets.active.fg_stroke.color = text;
        v.widgets.open.bg_fill = Color32::from_rgb(43, 44, 54);
        v.widgets.open.fg_stroke.color = text;
        v.selection.bg_fill = Color32::from_rgb(122, 31, 31);
        v.selection.stroke.color = Color32::WHITE;
        v.weak_text_color = Some(muted);
    } else {
        v.panel_fill = Color32::from_rgb(247, 245, 241);
        v.window_fill = Color32::from_rgb(255, 253, 249);
        v.faint_bg_color = Color32::from_rgb(239, 236, 230);
        v.extreme_bg_color = Color32::WHITE;
        v.code_bg_color = Color32::from_rgb(239, 236, 230);
        v.hyperlink_color = Color32::from_rgb(180, 24, 24);
        v.warn_fg_color = Color32::from_rgb(160, 100, 0);
        v.error_fg_color = Color32::from_rgb(180, 24, 24);
        let text = Color32::from_rgb(38, 34, 31);
        let muted = Color32::from_rgb(104, 98, 92);
        v.widgets.noninteractive.bg_fill = Color32::from_rgb(239, 236, 230);
        v.widgets.noninteractive.weak_bg_fill = Color32::from_rgb(239, 236, 230);
        v.widgets.noninteractive.fg_stroke.color = text;
        v.widgets.noninteractive.bg_stroke.color = Color32::from_rgb(208, 202, 192);
        v.widgets.inactive.bg_fill = Color32::from_rgb(233, 229, 220);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(233, 229, 220);
        v.widgets.inactive.fg_stroke.color = text;
        v.widgets.inactive.bg_stroke.color = Color32::from_rgb(196, 189, 176);
        v.widgets.hovered.bg_fill = Color32::from_rgb(222, 216, 204);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(222, 216, 204);
        v.widgets.hovered.fg_stroke.color = text;
        v.widgets.hovered.bg_stroke.color = Color32::from_rgb(168, 158, 142);
        v.widgets.active.bg_fill = accent;
        v.widgets.active.weak_bg_fill = accent;
        v.widgets.active.fg_stroke.color = text;
        v.widgets.open.bg_fill = Color32::from_rgb(233, 229, 220);
        v.widgets.open.fg_stroke.color = text;
        v.selection.bg_fill = Color32::from_rgb(243, 193, 187);
        v.selection.stroke.color = text;
        v.weak_text_color = Some(muted);
    }
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = egui::CornerRadius::same(6);
    }
    v.window_corner_radius = egui::CornerRadius::same(8);
    v.menu_corner_radius = egui::CornerRadius::same(8);
    v
}

/// グループ枠の見出し（CubePDF/Lhaplus等の「枠＋見出し」型）。
fn group_heading(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .strong()
            .size(15.0)
            .color(ui.visuals().text_color()),
    );
    ui.add_space(2.0);
}

/// 説明文（項目の下に小さく置く。デジタル庁デザインシステムの
/// サポートテキスト型：プレースホルダに頼らず常時見える場所へ）。
fn support_text(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .small()
            .color(ui.visuals().weak_text_color()),
    );
}

/// カード枠（v1.2.0）。パネル地より一段明るい面に細い境界線と
/// 大きめの角丸を付け、カテゴリーのまとまりを見分けやすくする。
/// ダーク（墨色）／ライト（生成り）の両テーマで成立するよう
/// Visualsの色だけから組み立てる。
fn card<R>(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let visuals = ui.visuals();
    egui::Frame::new()
        .fill(visuals.window_fill)
        .stroke(egui::Stroke::new(
            1.0_f32,
            visuals.widgets.noninteractive.bg_stroke.color,
        ))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui)
        })
        .inner
}

/// 画像を指定サイズにカバー（中央クロップ）で描く。無ければ
/// プレースホルダ（淡い面＋表示名の頭文字）を描く（v1.3.0）。
fn draw_cover_or_placeholder(
    ui: &mut egui::Ui,
    tex: Option<&egui::TextureHandle>,
    size: egui::Vec2,
    label: &str,
) {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    match tex {
        Some(tex) => {
            let tex_size = tex.size_vec2();
            // カバー用UV: 対象アスペクトに合わせて中央を切り取る
            let target_ratio = size.x / size.y;
            let tex_ratio = tex_size.x / tex_size.y;
            let uv = if tex_ratio > target_ratio {
                let w = target_ratio / tex_ratio;
                let x0 = (1.0 - w) / 2.0;
                egui::Rect::from_min_max(egui::pos2(x0, 0.0), egui::pos2(x0 + w, 1.0))
            } else {
                let h = tex_ratio / target_ratio;
                let y0 = (1.0 - h) / 2.0;
                egui::Rect::from_min_max(egui::pos2(0.0, y0), egui::pos2(1.0, y0 + h))
            };
            painter.image(tex.id(), rect, uv, egui::Color32::WHITE);
        }
        None => {
            painter.rect_filled(
                rect,
                egui::CornerRadius::same(8),
                ui.visuals().faint_bg_color,
            );
            let initial: String = label.chars().take(1).collect();
            if !initial.is_empty() {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    initial,
                    egui::FontId::proportional(24.0),
                    ui.visuals().weak_text_color(),
                );
            }
        }
    }
}

/// 手順カードの見出し（①②③＋赤い番号）。
fn step_heading(ui: &mut egui::Ui, step: &str, text: &str) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(step)
                .strong()
                .size(16.0)
                .color(egui::Color32::from_rgb(200, 30, 30)),
        );
        ui.label(egui::RichText::new(text).strong().size(15.0));
    });
    ui.add_space(4.0);
}

/// 文字列先頭が `YYYY-MM-DD` 形式ならその部分を返す。
fn date_prefix(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    let digit = |i: usize| bytes[i].is_ascii_digit();
    if digit(0)
        && digit(1)
        && digit(2)
        && digit(3)
        && bytes[4] == b'-'
        && digit(5)
        && digit(6)
        && bytes[7] == b'-'
        && digit(8)
        && digit(9)
    {
        Some(&text[..10])
    } else {
        None
    }
}

/// サムネイルカードの補助ラベル（推定投稿日 × 枚数）。
/// 投稿フォルダ内（`投稿日_投稿ID/連番_画像ID`）はフォルダ名の日付と
/// 同フォルダの枚数、チャンネル直下の1枚投稿
/// （`投稿日_投稿ID_連番_画像ID`）はファイル名の日付と1枚を表示する。
fn thumb_meta_label(path: &Path, sibling_count: usize) -> String {
    let parent_name = path
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if let Some(date) = date_prefix(&parent_name) {
        return format!("{date} ×{sibling_count}");
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if let Some(date) = date_prefix(&file_name) {
        return format!("{date} ×1");
    }
    if parent_name.is_empty() {
        format!("×{sibling_count}")
    } else {
        format!("{parent_name} ×{sibling_count}")
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events();
        self.poll_test();
        self.poll_profiles();
        self.poll_channel_images(ctx);
        // 言語切替に即時追従させるため、このフレームの翻訳テーブルを複製して使う
        let tr = self.i18n.clone();
        if self.social_textures.is_none() {
            self.social_textures = Some(load_social_textures(ctx));
        }
        if self.running
            || self.test_receiver.is_some()
            || !self.profile_fetching.is_empty()
            || !self.channel_image_inflight.is_empty()
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        // テーマ適用（変わったときだけ差し替える）
        let dark = match self.settings.theme {
            ThemeSetting::Dark => true,
            ThemeSetting::Light => false,
            ThemeSetting::System => self.system_dark,
        };
        if self.applied_dark != Some(dark) {
            ctx.set_visuals(theme_visuals(dark));
            ctx.style_mut(|style| {
                style.spacing.item_spacing = egui::vec2(8.0, 6.0);
                style.spacing.button_padding = egui::vec2(10.0, 5.0);
                style.spacing.indent = 18.0;
            });
            self.applied_dark = Some(dark);
        }

        // フォルダのドラッグ&ドロップで保存先を指定
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !self.running {
            if let Some(path) = dropped.into_iter().next() {
                let dir = if path.is_dir() {
                    path
                } else {
                    path.parent().map(Path::to_path_buf).unwrap_or(path)
                };
                self.settings.output_dir = dir.to_string_lossy().to_string();
                self.note_recent_output();
                self.persist_settings();
                self.refresh_thumbs();
                self.status_key = "status.output_changed";
                self.status_args = vec![("path", self.settings.output_dir.clone())];
                self.status_raw = None;
            }
        }

        // 左サイドナビ（秀丸の設定ツリー／FastCopyの一般設定サイドバー／
        // Twitter-X-Media-Batch-Downloaderの左ナビ型）。
        // タブが3つでも、将来増えても破綻しない縦型にする。
        egui::SidePanel::left("nav")
            .exact_width(192.0)
            .resizable(false)
            .show(ctx, |ui| {
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("YouTube Community\nDownloader")
                        .strong()
                        .size(17.0),
                );
                ui.label(
                    egui::RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                        .small()
                        .color(ui.visuals().weak_text_color()),
                );
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                for (tab, label) in [
                    (MainTab::Main, tr.t("tab.main")),
                    (
                        MainTab::Channels,
                        format!(
                            "{}  ({})",
                            tr.t("tab.channels"),
                            self.settings.channels.len()
                        ),
                    ),
                    (MainTab::Settings, tr.t("tab.settings")),
                    (MainTab::Account, tr.t("tab.account")),
                ] {
                    let selected = self.tab == tab;
                    let fill = if selected {
                        egui::Color32::from_rgb(200, 30, 30)
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    let text_color = if selected {
                        egui::Color32::WHITE
                    } else {
                        ui.visuals().text_color()
                    };
                    let btn =
                        egui::Button::new(egui::RichText::new(label).size(15.0).color(text_color))
                            .fill(fill)
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(egui::CornerRadius::same(6));
                    if ui.add_sized([ui.available_width(), 38.0], btn).clicked() {
                        self.tab = tab;
                    }
                    ui.add_space(4.0);
                }
                // ナビ下部にアカウント状態を常時表示（業務系ソフトの型）
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(8.0);
                    let cookie_set = !self.cookie.trim().is_empty();
                    let dot = if cookie_set {
                        egui::Color32::from_rgb(70, 180, 90)
                    } else {
                        ui.visuals().weak_text_color()
                    };
                    ui.horizontal(|ui| {
                        ui.colored_label(dot, "●");
                        let name = if self.settings.account_name.trim().is_empty() {
                            tr.t("tab.account")
                        } else {
                            self.settings.account_name.clone()
                        };
                        ui.label(egui::RichText::new(name).small());
                    });
                    // ソーシャルアイコン（邪魔にならないようナビ下部に小さく）
                    ui.add_space(6.0);
                    if let Some(textures) = &self.social_textures {
                        ui.horizontal(|ui| {
                            // GitHub公式マークはテーマに応じて黒（ライト）/白（ダーク）
                            let github_tex = if dark { &textures[1] } else { &textures[0] };
                            for (tex, key, url) in [
                                (github_tex, "social.github", GITHUB_URL),
                                (&textures[2], "social.huggingface", HUGGINGFACE_URL),
                                (&textures[3], "social.kofi_support", KOFI_URL),
                            ] {
                                let btn = egui::Button::image((tex.id(), egui::vec2(26.0, 26.0)))
                                    .fill(egui::Color32::TRANSPARENT)
                                    .stroke(egui::Stroke::NONE);
                                if ui.add(btn).on_hover_text(tr.t(key)).clicked() {
                                    open_url(url);
                                }
                            }
                        });
                    }
                });
            });

        // ステータスバー常設（秀丸・Explzh等の定番型）。
        // どのタブでも実行状態と現在ロケールが分かる。
        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let dot = if self.running {
                    egui::Color32::from_rgb(240, 180, 80)
                } else {
                    egui::Color32::from_rgb(70, 180, 90)
                };
                ui.colored_label(dot, "●");
                ui.label(egui::RichText::new(self.status_text()).small());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(self.i18n.locale().to_string())
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    );
                });
            });
        });

        // 下部固定アクションバー（v1.2.0）。メイン／登録チャンネルでは
        // 開始ボタンを大きく置き、再開・停止を脇に並べる。
        // ステータスバーの上に積むので、ログや一覧をスクロールしても残る。
        if matches!(self.tab, MainTab::Main | MainTab::Channels) {
            egui::TopBottomPanel::bottom("action_bar").show(ctx, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let (label, start_registered) = match self.tab {
                        MainTab::Channels => (tr.t("button.run_registered"), true),
                        _ => (tr.t("button.run_input"), false),
                    };
                    let start_clicked = ui
                        .add_enabled(!self.running, primary_button_big(&label))
                        .clicked();
                    if ui
                        .add_enabled(
                            !self.running && self.unfinished.is_some(),
                            egui::Button::new(tr.t("button.resume")),
                        )
                        .clicked()
                    {
                        self.start_resume();
                    }
                    if ui
                        .add_enabled(self.running, egui::Button::new(tr.t("button.cancel")))
                        .clicked()
                    {
                        self.cancel.store(true, Ordering::Relaxed);
                        self.set_status("status.cancelling");
                    }
                    if start_clicked {
                        if start_registered {
                            self.start_registered_channels();
                        } else {
                            self.start_input_channels();
                        }
                    }
                });
                ui.add_space(4.0);
            });
        }

        egui::CentralPanel::default().show(ctx, |ui| match self.tab {
            MainTab::Main => self.ui_main(ui, &tr),
            MainTab::Channels => self.ui_channels(ui, &tr),
            MainTab::Settings => self.ui_settings(ui, &tr),
            MainTab::Account => self.ui_account(ui, &tr),
        });

        // 拡大プレビュー
        if let Some((path, tex)) = self.preview.clone() {
            let mut open = true;
            egui::Window::new(tr.t("preview.title"))
                .open(&mut open)
                .resizable(true)
                .show(ctx, |ui| {
                    ui.label(path.to_string_lossy());
                    let size = tex.size_vec2();
                    let scale = (720.0 / size.x).min(560.0 / size.y).min(1.0);
                    ui.image((tex.id(), size * scale));
                    ui.horizontal(|ui| {
                        if ui.button(tr.t("button.open_folder")).clicked() {
                            open_in_folder(&path);
                        }
                        if ui.button(tr.t("button.copy_path")).clicked() {
                            ctx.copy_text(path.to_string_lossy().to_string());
                        }
                    });
                });
            if !open {
                self.preview = None;
            }
        }
    }
}

impl App {
    /// 接続テストの結果を受け取る。
    fn poll_test(&mut self) {
        let Some(rx) = self.test_receiver.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(result) => {
                let tr = self.i18n.clone();
                self.test_message = Some(match result {
                    Ok(logged_in) => {
                        format!("{} (LOGGED_IN: {})", tr.t("account.test_ok"), logged_in)
                    }
                    Err(e) => tr.tf("account.test_failed", &[("error", e)]),
                });
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.test_receiver = Some(rx);
            }
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
    }

    /// メインタブ（v1.2.0でカード化）。
    /// ①チャンネル入力 → ②保存先と形式の確認 → 下部アクションバーで実行、
    /// の一直線の流れにする。登録チャンネルの管理は専用カテゴリーへ分離し、
    /// ここからは件数表示と一括実行・移動だけを置いて導線を保つ。
    fn ui_main(&mut self, ui: &mut egui::Ui, tr: &Translations) {
        ui.heading(tr.t("tab.main"));
        support_text(ui, &tr.t("app.description"));
        ui.add_space(8.0);

        if let Some((channel, remaining)) = self.unfinished.clone() {
            let msg = tr.tf(
                "unfinished.banner",
                &[
                    (
                        "channel",
                        if channel.is_empty() {
                            tr.t("unfinished.not_started")
                        } else {
                            channel
                        },
                    ),
                    ("remaining", remaining.to_string()),
                ],
            );
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(egui::Color32::from_rgb(230, 160, 40), &msg);
                    if ui
                        .add_enabled(!self.running, egui::Button::new(tr.t("button.resume")))
                        .clicked()
                    {
                        self.start_resume();
                    }
                    if ui
                        .add_enabled(!self.running, egui::Button::new(tr.t("button.discard")))
                        .clicked()
                    {
                        self.discard_unfinished();
                    }
                });
            });
            ui.add_space(8.0);
        }

        // ① チャンネル入力
        card(ui, |ui| {
            step_heading(ui, "①", &tr.t("main.input_title"));
            ui.add_enabled(
                !self.running,
                egui::TextEdit::multiline(&mut self.channels_text)
                    .hint_text("@YouTube\nhttps://www.youtube.com/@GoogleJapan")
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(tr.t("channels.max_posts"));
                let mut text = self.settings.max_posts.to_string();
                if ui
                    .add_enabled(
                        !self.running,
                        egui::TextEdit::singleline(&mut text).desired_width(70.0),
                    )
                    .lost_focus()
                {
                    self.settings.max_posts = text.trim().parse().unwrap_or(0);
                    self.persist_settings();
                }
            });
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);
            // 登録チャンネルへの導線（一覧・編集は専用カテゴリー）
            ui.horizontal(|ui| {
                let enabled = self.settings.channels.iter().filter(|c| c.enabled).count();
                if ui
                    .button(format!(
                        "{}  ({enabled}/{})",
                        tr.t("tab.channels"),
                        self.settings.channels.len()
                    ))
                    .clicked()
                {
                    self.tab = MainTab::Channels;
                }
                if ui
                    .add_enabled(
                        !self.running,
                        egui::Button::new(tr.t("button.run_registered")),
                    )
                    .clicked()
                {
                    self.start_registered_channels();
                }
            });
        });
        ui.add_space(8.0);

        // ② 保存先と形式（確認用サマリー。変更はSettings／ドラッグ&ドロップ）
        card(ui, |ui| {
            step_heading(ui, "②", &tr.t("main.output_title"));
            let image_label = match self.settings.formats.image_format {
                ImageFormat::Original => tr.t("format.original"),
                other => other.label().to_string(),
            };
            let anim_label = match self.settings.formats.anim_format {
                AnimFormat::Original => tr.t("format.original"),
                other => other.label().to_string(),
            };
            // 2行のコンパクトなサマリー（下のログ／サムネイル領域を圧迫しない）
            ui.horizontal(|ui| {
                ui.label(tr.t("output.label"));
                ui.label(egui::RichText::new(&self.settings.output_dir).monospace());
                if ui.button(tr.t("button.open_settings")).clicked() {
                    self.tab = MainTab::Settings;
                }
            });
            ui.horizontal(|ui| {
                ui.label(format!("{} {}", tr.t("format.still"), image_label));
                ui.separator();
                ui.label(format!("{} {}", tr.t("format.animation"), anim_label));
                ui.separator();
                ui.label(format!(
                    "{} {} / 100",
                    tr.t("format.quality"),
                    self.settings.formats.quality
                ));
                ui.separator();
                ui.label(format!(
                    "{} {}",
                    tr.t("download.parallel"),
                    self.settings.parallel_downloads
                ));
            });
        });
        ui.add_space(6.0);

        let s = &self.stats;
        if s.images_found > 0 || self.running {
            let mut line = tr.tf(
                "stats.line",
                &[
                    ("channel", s.channel.clone()),
                    ("pages", s.pages.to_string()),
                    ("posts", s.posts.to_string()),
                    ("images", s.images_found.to_string()),
                    ("downloaded", s.downloaded.to_string()),
                    ("skipped", s.skipped.to_string()),
                    ("failed", s.failed.to_string()),
                ],
            );
            if s.active_downloads > 0 {
                line.push_str(" / ");
                line.push_str(&tr.tf("stats.active", &[("count", s.active_downloads.to_string())]));
            }
            ui.label(line);
            let done = s.downloaded + s.skipped + s.failed;
            if s.images_found > 0 {
                ui.add(
                    egui::ProgressBar::new((done as f32 / s.images_found as f32).min(1.0))
                        .show_percentage()
                        .fill(egui::Color32::from_rgb(200, 30, 30)),
                );
            }
            ui.add_space(6.0);
        }

        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.view, View::Log, tr.t("tab.log"));
            ui.selectable_value(
                &mut self.view,
                View::Thumbs,
                tr.tf(
                    "tab.thumbs",
                    &[("count", self.thumb_files.len().to_string())],
                ),
            );
            if self.view == View::Thumbs && ui.button(tr.t("button.reload")).clicked() {
                self.refresh_thumbs();
            }
            if self.view == View::Log && ui.button(tr.t("button.clear_log")).clicked() {
                self.log.clear();
            }
        });
        ui.separator();

        match self.view {
            View::Log => {
                egui::ScrollArea::vertical()
                    .id_salt("log")
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut self.log.as_str())
                                .font(egui::TextStyle::Monospace)
                                .desired_width(f32::INFINITY),
                        );
                    });
            }
            View::Thumbs => self.thumb_grid(ui, tr),
        }
    }

    /// 登録チャンネルカテゴリー（v1.2.0でメインから分離、v1.3.0でブロック表示）。
    /// 縦長のほぼ正方形のブロックを、ウィンドウ幅に応じて横並び数が
    /// 変わるグリッドで表示する。ブロック内はヘッダー画像・アイコン・
    /// 表示名・ユーザー名（@handle）・ユーザーID（UC…）。
    /// 有効/無効・削除・追加・一括実行（アクションバー）は従来どおり。
    fn ui_channels(&mut self, ui: &mut egui::Ui, tr: &Translations) {
        ui.heading(format!(
            "{}  ({})",
            tr.t("tab.channels"),
            self.settings.channels.len()
        ));
        support_text(ui, &tr.t("channels.registered_label"));
        ui.add_space(8.0);

        // プロフィール未取得の登録は画面表示時に補完取得する（失敗しても壊さない）
        if !self.running {
            let missing: Vec<String> = self
                .settings
                .channels
                .iter()
                .filter(|c| !c.has_profile())
                .map(|c| c.input.clone())
                .collect();
            for input in missing {
                self.request_profile_fetch(&input);
            }
        }

        // 追加フォーム
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let resp = ui.add_enabled(
                    !self.running,
                    egui::TextEdit::singleline(&mut self.new_channel)
                        .hint_text(tr.t("channels.new_hint"))
                        .desired_width(360.0),
                );
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui
                    .add_enabled(
                        !self.running,
                        egui::Button::new(tr.t("button.add_registered")),
                    )
                    .clicked()
                    || enter
                {
                    let input = self.new_channel.trim().to_string();
                    if !input.is_empty()
                        && !self.settings.channels.iter().any(|c| {
                            youtube_community_downloader::urlx::channel_input_key(&c.input)
                                == youtube_community_downloader::urlx::channel_input_key(&input)
                        })
                    {
                        self.settings
                            .channels
                            .push(RegisteredChannel::new(input.clone()));
                        self.new_channel.clear();
                        self.persist_settings();
                        self.request_profile_fetch(&input);
                    }
                }
            });
        });
        ui.add_space(8.0);

        if self.settings.channels.is_empty() {
            ui.label(tr.t("channels.none"));
            return;
        }

        // ブロックの寸法: 目標幅236pxで列数を決め、余白を均等に配る。
        // 高さは幅の約1.24倍（縦長のほぼ正方形）。
        let spacing = 10.0f32;
        let avail = ui.available_width();
        let cols = (((avail + spacing) / (236.0 + spacing)).floor() as usize).max(1);
        let cell_w = ((avail - spacing * (cols as f32 - 1.0)) / cols as f32).clamp(190.0, 280.0);
        let cell_h = cell_w * 1.24;
        let rows = self.settings.channels.len().div_ceil(cols);
        let channels = self.settings.channels.clone();
        let ctx = ui.ctx().clone();
        let mut toggle_idx: Option<usize> = None;
        let mut delete_idx: Option<usize> = None;

        egui::ScrollArea::vertical()
            .id_salt("registered_blocks")
            .auto_shrink([false, false])
            .show_rows(ui, cell_h + spacing, rows, |ui, row_range| {
                for row in row_range {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = spacing;
                        for col in 0..cols {
                            let idx = row * cols + col;
                            let Some(ch) = channels.get(idx) else {
                                break;
                            };
                            let (toggle, delete) =
                                self.channel_block(ui, tr, &ctx, ch, cell_w, cell_h);
                            if toggle {
                                toggle_idx = Some(idx);
                            }
                            if delete {
                                delete_idx = Some(idx);
                            }
                        }
                    });
                    ui.add_space(spacing);
                }
            });

        let mut changed = false;
        let mut deleted = false;
        if let Some(i) = toggle_idx {
            if let Some(ch) = self.settings.channels.get_mut(i) {
                ch.enabled = !ch.enabled;
                changed = true;
            }
        }
        if let Some(i) = delete_idx {
            if i < self.settings.channels.len() {
                self.settings.channels.remove(i);
                changed = true;
                deleted = true;
            }
        }
        if deleted {
            self.persist_settings_after_delete();
        } else if changed {
            self.persist_settings();
        }
    }

    /// 登録チャンネル1件分のブロック。戻り値は (有効切替, 削除)。
    fn channel_block(
        &mut self,
        ui: &mut egui::Ui,
        tr: &Translations,
        ctx: &egui::Context,
        ch: &RegisteredChannel,
        cell_w: f32,
        cell_h: f32,
    ) -> (bool, bool) {
        let visuals = ui.visuals().clone();
        let accent = egui::Color32::from_rgb(200, 30, 30);
        let stroke = if ch.enabled {
            egui::Stroke::new(2.0_f32, accent)
        } else {
            egui::Stroke::new(1.0_f32, visuals.widgets.noninteractive.bg_stroke.color)
        };
        let mut toggle = false;
        let mut delete = false;
        let banner_tex = self.channel_texture(ctx, &ch.banner_url, 640);
        let avatar_tex = self.channel_texture(ctx, &ch.avatar_url, 256);
        let fetching = self.profile_fetching.contains(&ch.input);
        egui::Frame::new()
            .fill(visuals.window_fill)
            .stroke(stroke)
            .corner_radius(egui::CornerRadius::same(12))
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(cell_w - 24.0);
                    ui.set_height(cell_h - 24.0);
                    let inner_w = cell_w - 24.0;
                    // ヘッダー画像（上部、横いっぱい）
                    draw_cover_or_placeholder(
                        ui,
                        banner_tex.as_ref(),
                        egui::vec2(inner_w, 64.0),
                        &ch.display_name,
                    );
                    ui.add_space(8.0);
                    // アイコン＋表示名
                    ui.horizontal(|ui| {
                        match &avatar_tex {
                            Some(tex) => {
                                ui.add(
                                    egui::Image::new((tex.id(), egui::vec2(56.0, 56.0)))
                                        .fit_to_exact_size(egui::vec2(56.0, 56.0))
                                        .corner_radius(egui::CornerRadius::same(28)),
                                );
                            }
                            None => {
                                draw_cover_or_placeholder(
                                    ui,
                                    None,
                                    egui::vec2(56.0, 56.0),
                                    &ch.display_name,
                                );
                            }
                        }
                        ui.vertical(|ui| {
                            let name = if ch.display_name.is_empty() {
                                ch.input.clone()
                            } else {
                                ch.display_name.clone()
                            };
                            let color = if ch.enabled {
                                visuals.text_color()
                            } else {
                                visuals.weak_text_color()
                            };
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&name).strong().size(16.0).color(color),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&name);
                            if fetching {
                                ui.label(
                                    egui::RichText::new(tr.t("channels.fetching"))
                                        .small()
                                        .color(visuals.weak_text_color()),
                                );
                            }
                        });
                    });
                    ui.add_space(6.0);
                    // ユーザー名（@handle）とユーザーID（UC…）
                    let handle = if ch.handle.is_empty() {
                        ch.input.clone()
                    } else {
                        ch.handle.clone()
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&handle)
                                .size(14.0)
                                .color(visuals.weak_text_color()),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&handle);
                    if !ch.channel_id.is_empty() {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&ch.channel_id)
                                    .small()
                                    .monospace()
                                    .color(visuals.weak_text_color()),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&ch.channel_id);
                    }
                    // 下部: 有効切替と削除
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                        ui.horizontal(|ui| {
                            let mut enabled = ch.enabled;
                            if ui
                                .add_enabled(
                                    !self.running,
                                    egui::Checkbox::new(&mut enabled, tr.t("channels.enabled")),
                                )
                                .changed()
                            {
                                toggle = true;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_enabled(
                                            !self.running,
                                            egui::Button::new(tr.t("button.delete")),
                                        )
                                        .clicked()
                                    {
                                        delete = true;
                                    }
                                },
                            );
                        });
                    });
                });
            });
        (toggle, delete)
    }

    /// Settingsタブ。CubePDF/Lhaplus型のグループ枠＋ラベル左整列。
    /// 見出しと「Language」は全言語で固定英語表示。
    fn ui_settings(&mut self, ui: &mut egui::Ui, tr: &Translations) {
        ui.heading(tr.t("tab.settings"));
        ui.add_space(8.0);
        egui::ScrollArea::vertical()
            .id_salt("settings")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // 表示（Language / テーマ）
                card(ui, |ui| {
                    group_heading(ui, &tr.t("settings.display_title"));
                    egui::Grid::new("settings_display")
                        .num_columns(2)
                        .spacing([16.0, 10.0])
                        .show(ui, |ui| {
                            ui.label(tr.t("language.label"));
                            ui.horizontal(|ui| {
                                let mut lang = self.settings.language;
                                let lang_label = |l: LanguageSetting| match l {
                                    LanguageSetting::System => tr.t("language.system"),
                                    LanguageSetting::Locale(code) => match locale_info(code) {
                                        Some(info) => {
                                            format!("{} ({})", info.native_name, info.code)
                                        }
                                        None => code.to_string(),
                                    },
                                };
                                egui::ComboBox::from_id_salt("language")
                                    .selected_text(lang_label(lang))
                                    .width(260.0)
                                    .height(420.0)
                                    .show_ui(ui, |ui| {
                                        for setting in LanguageSetting::all_options() {
                                            ui.selectable_value(
                                                &mut lang,
                                                setting,
                                                lang_label(setting),
                                            );
                                        }
                                    });
                                if lang != self.settings.language {
                                    self.apply_language(&ui.ctx().clone(), lang);
                                }
                                ui.label(
                                    egui::RichText::new(tr.tf(
                                        "language.current",
                                        &[("locale", self.i18n.locale().to_string())],
                                    ))
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                                );
                            });
                            ui.end_row();

                            ui.label(tr.t("settings.theme"));
                            ui.horizontal(|ui| {
                                let before = self.settings.theme;
                                ui.radio_value(
                                    &mut self.settings.theme,
                                    ThemeSetting::System,
                                    tr.t("theme.system"),
                                );
                                ui.radio_value(
                                    &mut self.settings.theme,
                                    ThemeSetting::Dark,
                                    tr.t("theme.dark"),
                                );
                                ui.radio_value(
                                    &mut self.settings.theme,
                                    ThemeSetting::Light,
                                    tr.t("theme.light"),
                                );
                                if self.settings.theme != before {
                                    self.persist_settings();
                                }
                            });
                            ui.end_row();
                        });
                });
                ui.add_space(8.0);

                // 保存先
                card(ui, |ui| {
                    group_heading(ui, &tr.t("output.label"));
                    ui.horizontal(|ui| {
                        let resp = ui.add_enabled(
                            !self.running,
                            egui::TextEdit::singleline(&mut self.settings.output_dir)
                                .desired_width(380.0)
                                .hint_text(tr.t("output.hint")),
                        );
                        if resp.lost_focus() {
                            self.note_recent_output();
                            self.persist_settings();
                            self.refresh_thumbs();
                        }
                        if ui
                            .add_enabled(
                                !self.running,
                                egui::Button::new(tr.t("output.pick_folder")),
                            )
                            .clicked()
                        {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                self.settings.output_dir = dir.to_string_lossy().to_string();
                                self.note_recent_output();
                                self.persist_settings();
                                self.refresh_thumbs();
                            }
                        }
                        if ui
                            .add_enabled(!self.running, egui::Button::new(tr.t("output.default")))
                            .clicked()
                        {
                            self.settings.output_dir = DEFAULT_OUTPUT_DIR.to_string();
                            self.note_recent_output();
                            self.persist_settings();
                            self.refresh_thumbs();
                        }
                        if !self.settings.recent_output_dirs.is_empty() {
                            let mut selected = self.settings.output_dir.clone();
                            egui::ComboBox::from_label(tr.t("output.recent_label"))
                                .selected_text(tr.t("output.history"))
                                .show_ui(ui, |ui| {
                                    for dir in self.settings.recent_output_dirs.clone() {
                                        ui.selectable_value(&mut selected, dir.clone(), &dir);
                                    }
                                });
                            if selected != self.settings.output_dir && !self.running {
                                self.settings.output_dir = selected;
                                self.note_recent_output();
                                self.persist_settings();
                                self.refresh_thumbs();
                            }
                        }
                    });
                    support_text(ui, &tr.t("output.hint"));
                });
                ui.add_space(8.0);

                // ダウンロード（v1.3.0: 並列ダウンロード数）
                card(ui, |ui| {
                    group_heading(ui, &tr.t("download.title"));
                    ui.horizontal(|ui| {
                        ui.label(tr.t("download.parallel"));
                        let before = self.settings.parallel_downloads;
                        let resp = ui.add_enabled(
                            !self.running,
                            egui::Slider::new(
                                &mut self.settings.parallel_downloads,
                                1..=youtube_community_downloader::state::MAX_PARALLEL_DOWNLOADS,
                            ),
                        );
                        // ドラッグ中は毎フレーム保存しない（状態ファイルが
                        // 大きい場合に重くなるため、離したときに保存する）
                        if self.settings.parallel_downloads != before
                            && !self.running
                            && !resp.dragged()
                        {
                            self.persist_settings();
                        }
                    });
                    support_text(ui, &tr.t("download.parallel_note"));
                });
                ui.add_space(8.0);

                // 保存形式（v2）
                card(ui, |ui| {
                    group_heading(ui, &tr.t("format.title"));
                    let before = self.settings.formats.clone();
                    egui::Grid::new("settings_format")
                        .num_columns(4)
                        .spacing([12.0, 10.0])
                        .show(ui, |ui| {
                            ui.label(tr.t("format.still"));
                            let image_fmt_label = |fmt: ImageFormat| match fmt {
                                ImageFormat::Original => tr.t("format.original"),
                                other => other.label().to_string(),
                            };
                            egui::ComboBox::from_id_salt("image_format")
                                .selected_text(image_fmt_label(self.settings.formats.image_format))
                                .show_ui(ui, |ui| {
                                    for fmt in ImageFormat::ALL {
                                        ui.selectable_value(
                                            &mut self.settings.formats.image_format,
                                            fmt,
                                            image_fmt_label(fmt),
                                        );
                                    }
                                });
                            ui.label(tr.t("format.animation"));
                            let anim_fmt_label = |fmt: AnimFormat| match fmt {
                                AnimFormat::Original => tr.t("format.original"),
                                other => other.label().to_string(),
                            };
                            egui::ComboBox::from_id_salt("anim_format")
                                .selected_text(anim_fmt_label(self.settings.formats.anim_format))
                                .show_ui(ui, |ui| {
                                    for fmt in AnimFormat::ALL {
                                        ui.selectable_value(
                                            &mut self.settings.formats.anim_format,
                                            fmt,
                                            anim_fmt_label(fmt),
                                        );
                                    }
                                });
                            ui.end_row();
                            ui.label(tr.t("format.quality"));
                            ui.add_enabled(
                                !self.running,
                                egui::Slider::new(&mut self.settings.formats.quality, 1..=100)
                                    .suffix(" / 100"),
                            );
                            ui.end_row();
                        });
                    ui.horizontal(|ui| {
                        ui.label("ffmpeg:");
                        let resp = ui.add_enabled(
                            !self.running,
                            egui::TextEdit::singleline(&mut self.settings.formats.ffmpeg_path)
                                .desired_width(300.0)
                                .hint_text(tr.t("format.ffmpeg_hint")),
                        );
                        if resp.lost_focus() {
                            self.refresh_ffmpeg_status();
                            self.persist_settings();
                        }
                        if ui
                            .add_enabled(!self.running, egui::Button::new(tr.t("button.browse")))
                            .clicked()
                        {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("ffmpeg", &["exe"])
                                .pick_file()
                            {
                                self.settings.formats.ffmpeg_path =
                                    path.to_string_lossy().to_string();
                                self.refresh_ffmpeg_status();
                                self.persist_settings();
                            }
                        }
                        if ui.button(tr.t("button.redetect")).clicked() {
                            self.refresh_ffmpeg_status();
                        }
                    });
                    support_text(ui, &self.ffmpeg_status_text());
                    support_text(ui, &tr.t("format.note"));
                    if self.settings.formats != before && !self.running {
                        self.persist_settings();
                    }
                });
                ui.add_space(8.0);

                // データ（状態ファイルの場所と登録件数。復旧時の確認用）
                card(ui, |ui| {
                    group_heading(ui, &tr.t("settings.data_title"));
                    ui.label(tr.tf(
                        "settings.data_info",
                        &[
                            ("count", self.settings.channels.len().to_string()),
                            ("path", state_path().display().to_string()),
                        ],
                    ));
                    support_text(ui, &tr.t("settings.data_note"));
                });
            });
    }

    /// アカウントタブ。Becky!型に「アカウント通称 → 接続情報 → 接続テスト」
    /// の順で置く。Cookieはメモリのみ・永続化なし・パスワード入力なし。
    fn ui_account(&mut self, ui: &mut egui::Ui, tr: &Translations) {
        ui.heading(tr.t("tab.account"));
        ui.add_space(8.0);
        egui::ScrollArea::vertical()
            .id_salt("account")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                card(ui, |ui| {
                    group_heading(ui, &tr.t("account.title"));
                    egui::Grid::new("account_info")
                        .num_columns(2)
                        .spacing([16.0, 10.0])
                        .show(ui, |ui| {
                            ui.label(tr.t("account.name_label"));
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.settings.account_name)
                                    .hint_text(tr.t("account.name_hint"))
                                    .desired_width(320.0),
                            );
                            if resp.lost_focus() {
                                self.persist_settings();
                            }
                            ui.end_row();
                        });
                    let cookie = self.cookie.trim();
                    if cookie.is_empty() {
                        support_text(ui, &tr.t("account.cookie_status_unset"));
                    } else {
                        support_text(
                            ui,
                            &tr.tf(
                                "account.cookie_status_set",
                                &[("count", cookie.chars().count().to_string())],
                            ),
                        );
                    }
                });
                ui.add_space(8.0);

                card(ui, |ui| {
                    group_heading(ui, &tr.t("cookie.title"));
                    support_text(ui, &tr.t("cookie.description"));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_enabled(
                            !self.running,
                            egui::TextEdit::singleline(&mut self.cookie)
                                .password(!self.show_cookie)
                                .hint_text("SID=...; HSID=...; ...")
                                .desired_width(480.0),
                        );
                        ui.checkbox(&mut self.show_cookie, tr.t("cookie.show"));
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let testing = self.test_receiver.is_some();
                        if ui
                            .add_enabled(
                                !testing && !self.running,
                                primary_button(&tr.t("button.test_connection")),
                            )
                            .clicked()
                        {
                            if self.cookie.trim().is_empty() {
                                self.test_message = Some(tr.t("account.test_no_cookie"));
                            } else {
                                let cookie = self.cookie.trim().to_string();
                                let (tx, rx) = mpsc::channel();
                                self.test_receiver = Some(rx);
                                self.test_message = Some(tr.t("account.test_running"));
                                std::thread::spawn(move || {
                                    let _ = tx.send(
                                        youtube_community_downloader::youtube::test_cookie_connection(
                                            &cookie,
                                        ),
                                    );
                                });
                            }
                        }
                        if ui
                            .add_enabled(
                                !self.cookie.is_empty() && !self.running,
                                egui::Button::new(tr.t("button.clear_cookie")),
                            )
                            .clicked()
                        {
                            self.cookie.clear();
                            self.test_message = None;
                        }
                    });
                    if let Some(msg) = &self.test_message {
                        ui.add_space(4.0);
                        ui.label(msg);
                    }
                });
                ui.add_space(8.0);

                card(ui, |ui| {
                    group_heading(ui, &tr.t("account.howto_title"));
                    ui.label(tr.t("account.howto"));
                });
            });
    }
}

/// 主要ボタン（実行系）。赤い判子のように要所だけ強調する。
fn primary_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(
        egui::RichText::new(label)
            .color(egui::Color32::WHITE)
            .strong(),
    )
    .fill(egui::Color32::from_rgb(200, 30, 30))
}

/// アクションバーの開始ボタン（大きく、押し間違えにくいサイズ）。
fn primary_button_big(label: &str) -> egui::Button<'_> {
    egui::Button::new(
        egui::RichText::new(label)
            .color(egui::Color32::WHITE)
            .strong()
            .size(16.0),
    )
    .fill(egui::Color32::from_rgb(200, 30, 30))
    .corner_radius(egui::CornerRadius::same(8))
    .min_size(egui::vec2(260.0, 44.0))
}

impl App {
    fn thumb_grid(&mut self, ui: &mut egui::Ui, tr: &Translations) {
        if self.thumb_files.is_empty() {
            ui.label(tr.t("thumbs.empty"));
            return;
        }
        // カード1枚分の幅・高さ（画像エリア＋ファイル名＋投稿日/枚数）
        let cell_w = 176.0f32;
        let cell_h = 216.0f32;
        let cols = ((ui.available_width() / cell_w).floor() as usize).max(1);
        let rows = self.thumb_files.len().div_ceil(cols);
        let ctx = ui.ctx().clone();
        let mut load_budget = 6usize;
        let mut clicked: Option<PathBuf> = None;
        let mut need_repaint = false;

        egui::ScrollArea::vertical()
            .id_salt("thumbs")
            .auto_shrink([false, false])
            .show_rows(ui, cell_h, rows, |ui, row_range| {
                for row in row_range {
                    ui.horizontal(|ui| {
                        for col in 0..cols {
                            let idx = row * cols + col;
                            let Some(path) = self.thumb_files.get(idx).cloned() else {
                                break;
                            };
                            let sibling_count = path
                                .parent()
                                .and_then(|p| self.thumb_counts.get(p).copied())
                                .unwrap_or(1);
                            let visuals = ui.visuals().clone();
                            egui::Frame::new()
                                .fill(visuals.window_fill)
                                .stroke(egui::Stroke::new(
                                    1.0_f32,
                                    visuals.widgets.noninteractive.bg_stroke.color,
                                ))
                                .corner_radius(egui::CornerRadius::same(10))
                                .inner_margin(egui::Margin::same(8))
                                .show(ui, |ui| {
                                    // 親が横並び行のため、カード内は縦レイアウトで包む
                                    ui.vertical(|ui| {
                                        ui.set_width(cell_w - 24.0);
                                        ui.set_height(cell_h - 24.0);
                                        let tex = if !is_displayable(&path) {
                                            None
                                        } else if self.thumb_textures.contains_key(&path)
                                            || load_budget > 0
                                        {
                                            if !self.thumb_textures.contains_key(&path) {
                                                load_budget -= 1;
                                            }
                                            self.load_thumb(&ctx, &path)
                                        } else {
                                            need_repaint = true;
                                            None
                                        };
                                        // 画像エリアは固定高さで中央寄せし、カードの高さを揃える
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(cell_w - 24.0, 140.0),
                                            egui::Layout::top_down(egui::Align::Center),
                                            |ui| match tex {
                                                Some(tex) => {
                                                    let size = tex.size_vec2();
                                                    let scale = ((cell_w - 32.0) / size.x)
                                                        .min(140.0 / size.y)
                                                        .min(1.0);
                                                    if ui
                                                        .add(
                                                            egui::ImageButton::new((
                                                                tex.id(),
                                                                size * scale,
                                                            ))
                                                            .frame(false),
                                                        )
                                                        .on_hover_text(
                                                            path.to_string_lossy().to_string(),
                                                        )
                                                        .clicked()
                                                    {
                                                        clicked = Some(path.clone());
                                                    }
                                                }
                                                None => {
                                                    // jxl/mp4/mov/webm等は形式ラベルのプレースホルダ。
                                                    // クリックでフォルダを開く
                                                    let ext = path
                                                        .extension()
                                                        .map(|e| {
                                                            e.to_string_lossy().to_ascii_uppercase()
                                                        })
                                                        .unwrap_or_else(|| "?".to_string());
                                                    if ui
                                                        .add_sized(
                                                            [cell_w - 32.0, 140.0],
                                                            egui::Button::new(
                                                                egui::RichText::new(format!(
                                                                    "{ext}\n{}",
                                                                    tr.t("thumbs.no_preview")
                                                                ))
                                                                .size(16.0),
                                                            ),
                                                        )
                                                        .on_hover_text(
                                                            path.to_string_lossy().to_string(),
                                                        )
                                                        .clicked()
                                                    {
                                                        open_in_folder(&path);
                                                    }
                                                }
                                            },
                                        );
                                        let name = path
                                            .file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                            .to_string();
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&name).small().monospace(),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&name);
                                        ui.label(
                                            egui::RichText::new(thumb_meta_label(
                                                &path,
                                                sibling_count,
                                            ))
                                            .small()
                                            .color(ui.visuals().weak_text_color()),
                                        );
                                    });
                                });
                        }
                    });
                }
            });
        if need_repaint {
            ctx.request_repaint();
        }
        if let Some(path) = clicked {
            if let Some(tex) = load_texture(&ctx, &path, 1024) {
                self.preview = Some((path, tex));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_meta_post_folder() {
        // 投稿フォルダ内: フォルダ名の日付＋同フォルダ枚数
        let path = Path::new("chan [UCx]/2026-12-01_postid/02_imgid.jpg");
        assert_eq!(thumb_meta_label(path, 3), "2026-12-01 ×3");
    }

    #[test]
    fn thumb_meta_single_in_channel_folder() {
        // チャンネル直下の1枚投稿: ファイル名の日付＋1枚
        let path = Path::new("chan [UCx]/2026-12-02_postid_01_imgid.png");
        assert_eq!(thumb_meta_label(path, 40), "2026-12-02 ×1");
    }

    #[test]
    fn thumb_meta_fallback() {
        let path = Path::new("misc/photo.jpg");
        assert_eq!(thumb_meta_label(path, 5), "misc ×5");
        assert_eq!(date_prefix("2026-1-01_x"), None);
        assert_eq!(date_prefix("2026-12-01_x"), Some("2026-12-01"));
    }
}
