pub mod cli;
pub mod durable;
pub mod format;
pub mod i18n;
pub mod job;
pub mod meta;
pub mod state;
pub mod urlx;
pub mod youtube;

use std::path::PathBuf;

/// 進捗スナップショット（チャンネル単位でリセットされる）。
#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub channel: String,
    pub pages: usize,
    pub posts: usize,
    pub images_found: usize,
    pub downloaded: usize,
    pub skipped: usize,
    pub failed: usize,
    /// 現在同時にダウンロード中の件数（v1.3.0の並列ダウンロード）
    pub active_downloads: usize,
}

/// チャンネルのプロフィール情報（v1.3.0）。
/// 登録チャンネルのブロック表示（アイコン・ヘッダー・表示名・
/// ユーザー名・ユーザーID）に使う。取得できなかった項目は空文字。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelProfile {
    /// 元の入力（@handle / URL / UC…）。登録チャンネルとの対応付け用
    pub input: String,
    /// ユーザー名（@handle）
    pub handle: String,
    /// 表示名
    pub display_name: String,
    /// チャンネルID（UC…）
    pub channel_id: String,
    /// アイコン（アバター）画像URL
    pub avatar_url: String,
    /// ヘッダー（バナー）画像URL
    pub banner_url: String,
}

/// ワーカースレッドからGUI/CLIへ送るイベント。
#[derive(Debug, Clone)]
pub enum Event {
    Log(String),
    Progress(Stats),
    /// チャンネル情報を取得できた（登録チャンネル表示の更新用）
    ChannelProfile(ChannelProfile),
    Finished {
        ok: bool,
        message: String,
    },
}

#[derive(Debug, Clone)]
pub struct JobConfig {
    /// チャンネル入力（@ハンドル / URL / UC…）のリスト
    pub channels: Vec<String>,
    pub output_dir: PathBuf,
    /// 任意のCookieヘッダー文字列（メモリのみ、永続化しない）
    pub cookie: Option<String>,
    /// 1チャンネルあたりの投稿上限（0 = 無制限、最後まで）
    pub max_posts: usize,
    /// 保存形式設定（v2）
    pub formats: crate::format::FormatSettings,
    /// 画像ファイルの並列ダウンロード数（v1.3.0。1〜64）
    pub parallel_downloads: usize,
}

/// 初期保存先（相対指定）。表示・設定保存はこの文字列のままにし、
/// 実行時にexeのあるフォルダ基準で解決する（特定PCの絶対パスに依存しない）。
pub const DEFAULT_OUTPUT_DIR: &str = "downloads";

/// exeのあるフォルダ。取得できなければカレントディレクトリ。
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 保存先を実パスに解決する。絶対パスはそのまま、相対パスはexeフォルダ基準
/// （カレントディレクトリには依存しない）。
pub fn resolve_output_dir(path: &std::path::Path) -> PathBuf {
    resolve_output_dir_from(path, &exe_dir())
}

fn resolve_output_dir_from(path: &std::path::Path, base: &std::path::Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

/// 保存先設定の正規化。
/// - 空なら初期値 "downloads"
/// - 旧版の初期値（exe隣の downloads の絶対パス）と一致するものだけ
///   相対指定 "downloads" に移行する
/// - ユーザーが自分で指定した保存先はそのまま返す
pub fn normalize_output_setting(value: &str) -> String {
    normalize_output_setting_from(value, &exe_dir())
}

fn normalize_output_setting_from(value: &str, base: &std::path::Path) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return DEFAULT_OUTPUT_DIR.to_string();
    }
    let legacy_default = base.join(DEFAULT_OUTPUT_DIR);
    if paths_equal_for_compare(std::path::Path::new(trimmed), &legacy_default) {
        return DEFAULT_OUTPUT_DIR.to_string();
    }
    trimmed.to_string()
}

/// パス比較用に区切り文字と末尾スラッシュをそろえる。
/// Windowsでは大文字小文字を区別しない。
fn paths_equal_for_compare(a: &std::path::Path, b: &std::path::Path) -> bool {
    fn norm(p: &std::path::Path) -> String {
        let s = p.to_string_lossy().replace('\\', "/");
        let s = s.trim_end_matches('/').to_string();
        #[cfg(target_os = "windows")]
        {
            s.to_lowercase()
        }
        #[cfg(not(target_os = "windows"))]
        {
            s
        }
    }
    norm(a) == norm(b)
}

#[cfg(test)]
mod output_dir_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn relative_output_resolves_against_exe_dir() {
        let base = Path::new("/opt/app");
        assert_eq!(
            resolve_output_dir_from(Path::new("downloads"), base),
            PathBuf::from("/opt/app/downloads")
        );
        assert_eq!(
            resolve_output_dir_from(Path::new("sub/dir"), base),
            PathBuf::from("/opt/app/sub/dir")
        );
    }

    #[test]
    fn absolute_output_is_kept() {
        let base = Path::new("/opt/app");
        assert_eq!(
            resolve_output_dir_from(Path::new("/data/dl"), base),
            PathBuf::from("/data/dl")
        );
    }

    #[test]
    fn empty_setting_becomes_relative_default() {
        assert_eq!(
            normalize_output_setting_from("", Path::new("/opt/app")),
            "downloads"
        );
        assert_eq!(
            normalize_output_setting_from("  ", Path::new("/opt/app")),
            "downloads"
        );
    }

    #[test]
    fn legacy_absolute_default_migrates_to_relative() {
        let base = Path::new("/opt/app");
        assert_eq!(
            normalize_output_setting_from("/opt/app/downloads", base),
            "downloads"
        );
        assert_eq!(
            normalize_output_setting_from("/opt/app/downloads/", base),
            "downloads"
        );
    }

    #[test]
    fn user_chosen_output_is_kept() {
        let base = Path::new("/opt/app");
        assert_eq!(
            normalize_output_setting_from("/data/my-downloads", base),
            "/data/my-downloads"
        );
        assert_eq!(
            normalize_output_setting_from("my-downloads", base),
            "my-downloads"
        );
    }
}
