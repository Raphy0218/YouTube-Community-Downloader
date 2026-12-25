//! 設定・登録チャンネル・ジョブ進捗の永続化。
//!
//! PC再起動後も続きから再開できるよう、状態をJSONファイルに保存する。
//! 書き込みは一時ファイル→renameのアトミック方式で、直前の正常な状態を
//! `.bak` としても残す。Cookie等の認証情報は一切保存しない。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisteredChannel {
    pub input: String,
    pub enabled: bool,
    /// ユーザー名（@handle。v1.3.0で追加、未取得は空）
    #[serde(default)]
    pub handle: String,
    /// 表示名（v1.3.0で追加、未取得は空）
    #[serde(default)]
    pub display_name: String,
    /// チャンネルID（UC…。ユーザー名ではないURLのID。v1.3.0で追加）
    #[serde(default)]
    pub channel_id: String,
    /// アイコン（アバター）画像URL（v1.3.0で追加、未取得は空）
    #[serde(default)]
    pub avatar_url: String,
    /// ヘッダー（バナー）画像URL（v1.3.0で追加、未取得は空）
    #[serde(default)]
    pub banner_url: String,
}

impl RegisteredChannel {
    pub fn new(input: String) -> Self {
        Self {
            input,
            enabled: true,
            handle: String::new(),
            display_name: String::new(),
            channel_id: String::new(),
            avatar_url: String::new(),
            banner_url: String::new(),
        }
    }

    /// チャンネル情報（表示名・ID・アイコン・ヘッダー）が取得済みか。
    /// ヘッダーは無いチャンネルもあるため必須にしない。
    pub fn has_profile(&self) -> bool {
        !self.display_name.is_empty() && !self.channel_id.is_empty() && !self.avatar_url.is_empty()
    }

    /// 取得したプロフィールを反映する。空の項目は既存値を消さない。
    pub fn apply_profile(&mut self, profile: &crate::ChannelProfile) {
        if !profile.handle.is_empty() {
            self.handle = profile.handle.clone();
        }
        if !profile.display_name.is_empty() {
            self.display_name = profile.display_name.clone();
        }
        if !profile.channel_id.is_empty() {
            self.channel_id = profile.channel_id.clone();
        }
        if !profile.avatar_url.is_empty() {
            self.avatar_url = profile.avatar_url.clone();
        }
        if !profile.banner_url.is_empty() {
            self.banner_url = profile.banner_url.clone();
        }
    }
}

/// 並列ダウンロード数の既定値（v1.3.0）。
pub const DEFAULT_PARALLEL_DOWNLOADS: usize = 8;
/// 並列ダウンロード数の上限（v1.3.0）。
pub const MAX_PARALLEL_DOWNLOADS: usize = 64;

pub fn default_parallel_downloads() -> usize {
    DEFAULT_PARALLEL_DOWNLOADS
}

/// 並列ダウンロード数を 1〜=64 に丸める（0は既定値扱い）。
pub fn normalize_parallel_downloads(value: usize) -> usize {
    if value == 0 {
        DEFAULT_PARALLEL_DOWNLOADS
    } else {
        value.min(MAX_PARALLEL_DOWNLOADS)
    }
}

/// テーマ設定（v6で追加）。既定は従来表示に合わせたダーク。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeSetting {
    System,
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub output_dir: String,
    #[serde(default)]
    pub recent_output_dirs: Vec<String>,
    #[serde(default)]
    pub channels: Vec<RegisteredChannel>,
    #[serde(default)]
    pub max_posts: usize,
    /// 保存形式設定（v2で追加。v1のstate.jsonには無いのでdefault）
    #[serde(default)]
    pub formats: crate::format::FormatSettings,
    /// 表示言語（v4で追加。既定はSystem language＝OSの表示言語）
    #[serde(default)]
    pub language: crate::i18n::LanguageSetting,
    /// テーマ（v6で追加。既定はダーク）
    #[serde(default)]
    pub theme: ThemeSetting,
    /// アカウント名のメモ（v6で追加。Cookie自体は保存しない）
    #[serde(default)]
    pub account_name: String,
    /// 画像ファイルの並列ダウンロード数（v1.3.0で追加。1〜64、既定8）
    #[serde(default = "default_parallel_downloads")]
    pub parallel_downloads: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            output_dir: String::new(),
            recent_output_dirs: Vec::new(),
            channels: Vec::new(),
            max_posts: 0,
            formats: crate::format::FormatSettings::default(),
            language: crate::i18n::LanguageSetting::default(),
            theme: ThemeSetting::default(),
            account_name: String::new(),
            parallel_downloads: DEFAULT_PARALLEL_DOWNLOADS,
        }
    }
}

/// 途中だったチャンネルの再開情報。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CurrentChannel {
    pub input: String,
    pub channel_name: String,
    pub channel_id: String,
    /// チャンネルフォルダ名（保存先直下）
    pub folder_name: String,
    /// 次ページのcontinuation token（列挙完了なら None）
    pub next_token: Option<String>,
    pub enumeration_done: bool,
    pub pages: usize,
    pub posts_seen: usize,
    pub processed_post_ids: Vec<String>,
    /// 列挙済みだが未ダウンロードの画像
    pub pending_images: Vec<PendingImage>,
    #[serde(default)]
    pub images_found: usize,
    #[serde(default)]
    pub downloaded: usize,
    #[serde(default)]
    pub skipped: usize,
    #[serde(default)]
    pub failed: usize,
    /// posts.csv/jsonへ未反映の投稿レコード（途中終了でも失わないよう状態に保持）
    #[serde(default)]
    pub records_buffer: Vec<crate::meta::PostRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingImage {
    pub post_id: String,
    pub published_text: String,
    pub index_in_post: usize,
    /// 投稿内の画像総数。旧版の状態ファイルには無いため既定0（不明=従来どおり投稿フォルダ）
    #[serde(default)]
    pub images_in_post: usize,
    pub source_url: String,
    pub original_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobProgress {
    /// まだ開始していないチャンネル入力
    pub queue: Vec<String>,
    pub current: Option<CurrentChannel>,
    pub max_posts: usize,
    pub output_dir: String,
    /// ジョブ開始時の形式設定スナップショット（v2。再開時も同じ形式で続ける）
    #[serde(default)]
    pub formats: crate::format::FormatSettings,
    /// ジョブ開始時の並列ダウンロード数（v1.3.0。再開時も同じ強度で続ける）
    #[serde(default = "default_parallel_downloads")]
    pub parallel_downloads: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PersistedState {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub job: Option<JobProgress>,
    /// 画像URL（=s0化済み）→ 保存先相対パス（重複排除用）。
    /// v2ではキーに形式を付ける: "{url}|{ext}"（v1の "{url}" キーも読める）
    #[serde(default)]
    pub image_url_index: HashMap<String, String>,
    /// ファイルSHA-256 → 保存先相対パス（重複排除用）。
    /// v2では "{hash}|{ext}"（v1の "{hash}" キーも読める）
    #[serde(default)]
    pub hash_index: HashMap<String, String>,
}

/// 状態ファイルの場所。環境変数 YTCD_STATE で上書き可能（テスト用）。
pub fn state_path() -> PathBuf {
    if let Ok(p) = std::env::var("YTCD_STATE") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata)
                .join("YouTubeCommunityDownloader")
                .join("state.json");
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg)
                    .join("youtube-community-downloader")
                    .join("state.json");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".config")
                .join("youtube-community-downloader")
                .join("state.json");
        }
    }
    PathBuf::from("youtube-community-downloader-state.json")
}

pub fn load_state() -> PersistedState {
    let path = state_path();
    for candidate in [path.clone(), path.with_extension("json.bak")] {
        if let Ok(text) = std::fs::read_to_string(&candidate) {
            if let Ok(state) =
                serde_json::from_str::<PersistedState>(text.trim_start_matches('\u{feff}'))
            {
                return state;
            }
        }
    }
    PersistedState::default()
}

/// アトミックに保存する（一時ファイルに書いてrename、旧ファイルは.bakへ）。
pub fn save_state(state: &PersistedState) -> Result<(), String> {
    let path = state_path();
    save_state_to(&path, state)
}

pub fn save_state_to(path: &std::path::Path, state: &PersistedState) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("状態フォルダ作成失敗: {e}"))?;
    }
    let text = serde_json::to_string(state).map_err(|e| format!("状態の直列化失敗: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &text).map_err(|e| format!("状態書き込み失敗: {e}"))?;
    if path.exists() {
        let _ = std::fs::copy(path, path.with_extension("json.bak"));
    }
    // Windowsではrename先が存在すると失敗するため、先に消す
    #[cfg(target_os = "windows")]
    {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("状態ファイル置換失敗: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ycd-state-test-{}", std::process::id()));
        let path = dir.join("state.json");
        let mut state = PersistedState::default();
        state.settings.theme = ThemeSetting::Light;
        state.settings.account_name = "メイン".to_string();
        let mut channel = RegisteredChannel::new("@YouTube".to_string());
        channel.handle = "@YouTube".to_string();
        channel.display_name = "YouTube".to_string();
        channel.channel_id = "UCBR8-60-B28hp2BmDPdntcQ".to_string();
        channel.avatar_url = "https://yt3.googleusercontent.com/avatar=s900".to_string();
        channel.banner_url = "https://yt3.googleusercontent.com/banner=w2560".to_string();
        state.settings.channels.push(channel);
        state.settings.parallel_downloads = 16;
        state.job = Some(JobProgress {
            queue: vec!["@Android".to_string()],
            current: Some(CurrentChannel {
                input: "@YouTube".to_string(),
                channel_name: "YouTube".to_string(),
                channel_id: "UCxxx".to_string(),
                folder_name: "YouTube [UCxxx]".to_string(),
                next_token: Some("TOKEN".to_string()),
                enumeration_done: false,
                pages: 3,
                posts_seen: 30,
                processed_post_ids: vec!["Ugkx1".to_string()],
                pending_images: vec![],
                images_found: 0,
                downloaded: 0,
                skipped: 0,
                failed: 0,
                records_buffer: vec![],
            }),
            max_posts: 0,
            output_dir: "/tmp/downloads".to_string(),
            formats: crate::format::FormatSettings::default(),
            parallel_downloads: 16,
        });
        save_state_to(&path, &state).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let loaded: PersistedState = serde_json::from_str(&text).unwrap();
        assert_eq!(loaded.settings.channels[0].input, "@YouTube");
        assert_eq!(loaded.settings.channels[0].handle, "@YouTube");
        assert_eq!(loaded.settings.channels[0].display_name, "YouTube");
        assert_eq!(
            loaded.settings.channels[0].channel_id,
            "UCBR8-60-B28hp2BmDPdntcQ"
        );
        assert!(loaded.settings.channels[0].has_profile());
        assert_eq!(loaded.settings.parallel_downloads, 16);
        assert_eq!(loaded.settings.theme, ThemeSetting::Light);
        assert_eq!(loaded.settings.account_name, "メイン");
        let job = loaded.job.clone().unwrap();
        assert_eq!(job.queue, vec!["@Android".to_string()]);
        assert_eq!(job.current.unwrap().next_token.as_deref(), Some("TOKEN"));
        // 2回目保存で.bakができる
        save_state_to(&path, &loaded).unwrap();
        assert!(path.with_extension("json.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v1_state_json_still_loads() {
        // v1形式（formats無し）のstate.jsonが読めること
        let v1 = r#"{
            "settings": {"output_dir": "/tmp/dl", "recent_output_dirs": [],
                         "channels": [{"input": "@YouTube", "enabled": true}],
                         "max_posts": 10},
            "job": {"queue": ["@Android"], "current": null,
                    "max_posts": 0, "output_dir": "/tmp/dl"},
            "image_url_index": {"https://example.com/a=s0": "ch/post/01_a.jpg"},
            "hash_index": {"abc123": "ch/post/01_a.jpg"}
        }"#;
        let state: PersistedState = serde_json::from_str(v1).unwrap();
        assert_eq!(state.settings.output_dir, "/tmp/dl");
        assert_eq!(
            state.settings.formats.image_format,
            crate::format::ImageFormat::Original
        );
        assert_eq!(
            state.settings.formats.quality,
            crate::format::DEFAULT_QUALITY
        );
        // v4: language無しの旧state.jsonはSystem language扱い
        assert_eq!(
            state.settings.language,
            crate::i18n::LanguageSetting::System
        );
        // v6: theme/account_name無しの旧state.jsonはダーク＋空メモ扱い
        assert_eq!(state.settings.theme, ThemeSetting::Dark);
        assert_eq!(state.settings.account_name, "");
        // v1.3.0: プロフィール項目と並列数が無い旧state.jsonは
        // 未取得（空）＋既定8並列として読める
        assert_eq!(state.settings.channels[0].handle, "");
        assert!(!state.settings.channels[0].has_profile());
        assert_eq!(
            state.settings.parallel_downloads,
            DEFAULT_PARALLEL_DOWNLOADS
        );
        assert_eq!(
            state.job.as_ref().unwrap().parallel_downloads,
            DEFAULT_PARALLEL_DOWNLOADS
        );
        assert!(state.job.is_some());
    }

    #[test]
    fn parallel_downloads_normalization() {
        assert_eq!(normalize_parallel_downloads(0), DEFAULT_PARALLEL_DOWNLOADS);
        assert_eq!(normalize_parallel_downloads(1), 1);
        assert_eq!(normalize_parallel_downloads(64), 64);
        assert_eq!(normalize_parallel_downloads(1000), MAX_PARALLEL_DOWNLOADS);
        assert_eq!(
            Settings::default().parallel_downloads,
            DEFAULT_PARALLEL_DOWNLOADS
        );
    }
}
