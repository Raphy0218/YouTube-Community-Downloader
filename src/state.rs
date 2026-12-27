//! 設定・登録チャンネル・ジョブ進捗の永続化。
//!
//! PC再起動後も続きから再開できるよう、状態をJSONファイルに保存する。
//! 書き込みは一時ファイル→fsync→write-through置換の耐久方式で、
//! `.bak`（最新ミラー）と `.bak2`（直前世代）も同じ方式で残す。
//! 本体が壊れた場合はバックアップから復旧し、壊れたファイルは退避する。
//! Cookie等の認証情報は一切保存しない。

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
            // 保存形はデコード済み正規形にそろえる（v1.3.2）
            input: crate::urlx::canonical_channel_input(&input),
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
            self.handle = crate::urlx::normalize_handle(&profile.handle);
        }
        if !profile.display_name.is_empty() {
            self.display_name = crate::urlx::decode_display_text(&profile.display_name);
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

/// 旧版で保存されたパーセントエンコード形のユーザー名等を
/// デコード済みの形へ移行し、エンコード形とデコード形で
/// 二重登録になっていたものは情報の多い方へ統合する（v1.3.2）。
/// 変更があった場合は説明文を返す。実ファイルの書き換えは
/// 次回の通常保存に任せる（読み込みだけでは書き換えない）。
pub fn migrate_encoded_handles(state: &mut PersistedState) -> Option<String> {
    let mut changed = false;
    for channel in &mut state.settings.channels {
        let input = crate::urlx::canonical_channel_input(&channel.input);
        if input != channel.input {
            channel.input = input;
            changed = true;
        }
        let handle = crate::urlx::normalize_handle(&channel.handle);
        if handle != channel.handle {
            channel.handle = handle;
            changed = true;
        }
        let display_name = crate::urlx::decode_display_text(&channel.display_name);
        if display_name != channel.display_name {
            channel.display_name = display_name;
            changed = true;
        }
    }
    if let Some(job) = &mut state.job {
        for input in &mut job.queue {
            let canonical = crate::urlx::canonical_channel_input(input);
            if canonical != *input {
                *input = canonical;
                changed = true;
            }
        }
        if let Some(current) = &mut job.current {
            let canonical = crate::urlx::canonical_channel_input(&current.input);
            if canonical != current.input {
                current.input = canonical;
                changed = true;
            }
            let name = crate::urlx::decode_display_text(&current.channel_name);
            if name != current.channel_name {
                current.channel_name = name;
                changed = true;
            }
            // folder_name は既存フォルダとの対応を保つため変えない
            // （再開中のジョブだけ旧フォルダ名のまま続く）。
        }
    }

    // 重複統合: チャンネルID・ユーザー名・入力のいずれかが一致するもの
    let before = state.settings.channels.len();
    let mut merged: Vec<RegisteredChannel> = Vec::with_capacity(before);
    for channel in std::mem::take(&mut state.settings.channels) {
        match merged.iter_mut().find(|c| same_channel(c, &channel)) {
            Some(existing) => merge_channel(existing, channel),
            None => merged.push(channel),
        }
    }
    state.settings.channels = merged;
    let merged_count = before - state.settings.channels.len();
    if merged_count > 0 {
        changed = true;
    }

    if !changed {
        return None;
    }
    if merged_count > 0 {
        Some(format!(
            "日本語ユーザー名の表示を直し、重複していた登録{merged_count}件を統合しました"
        ))
    } else {
        Some("日本語ユーザー名の表示を直しました".to_string())
    }
}

/// 同じチャンネルの登録かどうか（エンコード形とデコード形を同一視）。
pub fn same_channel(a: &RegisteredChannel, b: &RegisteredChannel) -> bool {
    (!a.channel_id.is_empty() && a.channel_id == b.channel_id)
        || (!a.handle.is_empty()
            && !b.handle.is_empty()
            && crate::urlx::handle_key(&a.handle) == crate::urlx::handle_key(&b.handle))
        || (!a.input.is_empty()
            && crate::urlx::channel_input_key(&a.input) == crate::urlx::channel_input_key(&b.input))
}

/// プロフィール情報の充実度（統合時に多い方を残すための目安）。
fn profile_score(channel: &RegisteredChannel) -> usize {
    [
        &channel.handle,
        &channel.display_name,
        &channel.channel_id,
        &channel.avatar_url,
        &channel.banner_url,
    ]
    .iter()
    .filter(|v| !v.is_empty())
    .count()
}

/// 重複した登録を1件に統合する。情報の多い方を土台にし、
/// 空の項目はもう一方で補う。有効状態はどちらかが有効なら有効にし、
/// 取得済み情報と有効/無効が消えないようにする。
fn merge_channel(existing: &mut RegisteredChannel, other: RegisteredChannel) {
    let (mut base, fill) = if profile_score(&other) > profile_score(existing) {
        (other, existing.clone())
    } else {
        (existing.clone(), other)
    };
    if base.handle.is_empty() {
        base.handle = fill.handle;
    }
    if base.display_name.is_empty() {
        base.display_name = fill.display_name;
    }
    if base.channel_id.is_empty() {
        base.channel_id = fill.channel_id;
    }
    if base.avatar_url.is_empty() {
        base.avatar_url = fill.avatar_url;
    }
    if base.banner_url.is_empty() {
        base.banner_url = fill.banner_url;
    }
    base.enabled = base.enabled || fill.enabled;
    *existing = base;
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

/// 状態ファイルの読み込み結果。復旧・退避が起きた場合は
/// ユーザーへ知らせるための説明文（日本語）が付く。
pub struct LoadedState {
    pub state: PersistedState,
    pub notice: Option<String>,
}

fn parse_state_bytes(bytes: &[u8]) -> Option<PersistedState> {
    let text = std::str::from_utf8(bytes).ok()?;
    serde_json::from_str::<PersistedState>(text.trim_start_matches('\u{feff}')).ok()
}

enum Candidate {
    Missing,
    Valid(Box<PersistedState>),
    Corrupt,
}

fn read_candidate(path: &std::path::Path) -> Candidate {
    match std::fs::read(path) {
        Ok(bytes) => match parse_state_bytes(&bytes) {
            Some(state) => Candidate::Valid(Box::new(state)),
            None => Candidate::Corrupt,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Candidate::Missing,
        Err(_) => Candidate::Corrupt,
    }
}

/// 状態を読み込む。本体が壊れている・消えている場合は
/// `.bak`（最新ミラー）→ `.bak2`（直前世代）の順に復旧し、
/// 壊れたファイルは `.corrupt-<日時>` へ退避して上書きで消さない。
///
/// 本体が「正常だが登録チャンネルが空」で `.bak` に登録がある場合は、
/// 旧版の空上書き（フリーズ後の空扱い保存）を疑って `.bak` から復旧する。
/// 明示的な全削除では `.bak` も空になるため、その場合は空を尊重する。
pub fn load_state_with_report() -> LoadedState {
    load_state_from(&state_path())
}

pub fn load_state_from(path: &std::path::Path) -> LoadedState {
    // 状態ファイルは重複排除インデックスで数MBになるため、
    // バックアップは必要なときだけ読む（通常起動は本体のみ）。
    let bak = crate::durable::backup_path(path);
    let bak2 = crate::durable::backup2_path(path);
    let mut notices: Vec<String> = Vec::new();

    let quarantine = |notices: &mut Vec<String>, cand_path: &std::path::Path, label: &str| {
        match crate::durable::quarantine_corrupt(cand_path) {
            Some(dest) => notices.push(format!(
                "{label}が壊れていたため {} へ退避しました",
                dest.display()
            )),
            None => notices.push(format!("{label}が壊れていて読み込めませんでした")),
        }
    };

    let chosen = match read_candidate(path) {
        Candidate::Valid(state) if !state.settings.channels.is_empty() => Some(*state),
        Candidate::Valid(state) => {
            // 本体は正常でも登録が空で .bak に登録がある場合は空上書きを疑う。
            // 明示的な全削除では .bak も空になるため、その場合は空を尊重する。
            match read_candidate(&bak) {
                Candidate::Valid(bak_state) if !bak_state.settings.channels.is_empty() => {
                    notices.push(format!(
                        "登録チャンネルが空になっていたため、バックアップから{}件を復旧しました",
                        bak_state.settings.channels.len()
                    ));
                    Some(*bak_state)
                }
                Candidate::Corrupt => {
                    quarantine(&mut notices, &bak, "状態バックアップ(.bak)");
                    Some(*state)
                }
                _ => Some(*state),
            }
        }
        main => {
            if matches!(main, Candidate::Corrupt) {
                quarantine(&mut notices, path, "状態ファイル");
            }
            match read_candidate(&bak) {
                Candidate::Valid(state) => {
                    notices.push(format!(
                        "状態ファイルをバックアップ(.bak)から復旧しました（登録チャンネル{}件）",
                        state.settings.channels.len()
                    ));
                    Some(*state)
                }
                bak_c => {
                    if matches!(bak_c, Candidate::Corrupt) {
                        quarantine(&mut notices, &bak, "状態バックアップ(.bak)");
                    }
                    match read_candidate(&bak2) {
                        Candidate::Valid(state) => {
                            notices.push(format!(
                                "状態ファイルを直前世代のバックアップ(.bak2)から復旧しました（登録チャンネル{}件）",
                                state.settings.channels.len()
                            ));
                            Some(*state)
                        }
                        bak2_c => {
                            if matches!(bak2_c, Candidate::Corrupt) {
                                quarantine(&mut notices, &bak2, "状態バックアップ(.bak2)");
                            }
                            None
                        }
                    }
                }
            }
        }
    };

    match chosen {
        Some(mut state) => {
            // エンコード形ユーザー名の移行（v1.3.2）。
            // ファイル自体は次回の通常保存で書き換わる。
            if let Some(migration) = migrate_encoded_handles(&mut state) {
                notices.push(migration);
            }
            LoadedState {
                state,
                notice: if notices.is_empty() {
                    None
                } else {
                    Some(notices.join("。"))
                },
            }
        }
        None => {
            if !notices.is_empty() {
                notices.push(
                    "復旧できる状態が無かったため、初期状態で開始します（壊れたファイルは退避済みです）"
                        .to_string(),
                );
            }
            LoadedState {
                state: PersistedState::default(),
                notice: if notices.is_empty() {
                    None
                } else {
                    Some(notices.join("。"))
                },
            }
        }
    }
}

pub fn load_state() -> PersistedState {
    load_state_with_report().state
}

/// アトミックかつ耐久的に保存する（一時ファイル→fsync→write-through置換。
/// `.bak` 最新ミラーと `.bak2` 直前世代も同じ方式で書く）。
///
/// 登録チャンネルが空の状態で、既存ファイル（本体/.bak/.bak2）に
/// 登録がある場合は保存を拒否する（フリーズ後の空扱い上書き防止）。
/// ユーザーの明示的な全削除は `save_state_allow_empty_channels` を使う。
pub fn save_state(state: &PersistedState) -> Result<(), String> {
    save_state_to(&state_path(), state)
}

/// 明示的な全削除など、登録チャンネルを空にすることが意図的な場合の保存。
pub fn save_state_allow_empty_channels(state: &PersistedState) -> Result<(), String> {
    save_state_to_inner(&state_path(), state, true)
}

pub fn save_state_to(path: &std::path::Path, state: &PersistedState) -> Result<(), String> {
    save_state_to_inner(path, state, false)
}

fn save_state_to_inner(
    path: &std::path::Path,
    state: &PersistedState,
    allow_empty_channels: bool,
) -> Result<(), String> {
    if state.settings.channels.is_empty() && !allow_empty_channels {
        for candidate in [
            path.to_path_buf(),
            crate::durable::backup_path(path),
            crate::durable::backup2_path(path),
        ] {
            if let Candidate::Valid(existing) = read_candidate(&candidate) {
                if !existing.settings.channels.is_empty() {
                    return Err(format!(
                        "登録チャンネル{}件が消える保存を止めました（{} に登録が残っています）",
                        existing.settings.channels.len(),
                        candidate.display()
                    ));
                }
            }
        }
    }
    let text = serde_json::to_string(state).map_err(|e| format!("状態の直列化失敗: {e}"))?;
    crate::durable::write_with_backups(path, text.as_bytes(), &|bytes| {
        parse_state_bytes(bytes).is_some()
    })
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

    fn state_with_channels(inputs: &[&str]) -> PersistedState {
        let mut state = PersistedState::default();
        for input in inputs {
            state
                .settings
                .channels
                .push(RegisteredChannel::new(input.to_string()));
        }
        state
    }

    fn fresh_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ycd-state-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn zero_filled_main_recovers_from_bak_and_quarantines() {
        // フリーズで本体がゼロ埋め破損した再現
        let dir = fresh_dir("zero");
        let path = dir.join("state.json");
        save_state_to(&path, &state_with_channels(&["@A", "@B"])).unwrap();
        std::fs::write(&path, vec![0u8; 4096]).unwrap();
        let loaded = load_state_from(&path);
        assert_eq!(loaded.state.settings.channels.len(), 2);
        assert!(loaded.notice.is_some());
        // 壊れた本体は退避され、上書きで消えていない
        let quarantined: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .collect();
        assert_eq!(quarantined.len(), 1);
        assert_eq!(
            std::fs::read(quarantined[0].path()).unwrap(),
            vec![0u8; 4096]
        );
        // 復旧後の保存で本体が正常に戻る
        save_state_to(&path, &loaded.state).unwrap();
        assert_eq!(load_state_from(&path).state.settings.channels.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_main_recovers_from_bak() {
        // 旧方式の「消してからrename」の窓で本体が消えた再現
        let dir = fresh_dir("missing");
        let path = dir.join("state.json");
        save_state_to(&path, &state_with_channels(&["@A"])).unwrap();
        std::fs::remove_file(&path).unwrap();
        let loaded = load_state_from(&path);
        assert_eq!(loaded.state.settings.channels.len(), 1);
        assert!(loaded.notice.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_main_and_bak_recover_from_bak2() {
        let dir = fresh_dir("bak2");
        let path = dir.join("state.json");
        save_state_to(&path, &state_with_channels(&["@A"])).unwrap();
        save_state_to(&path, &state_with_channels(&["@A", "@B"])).unwrap();
        std::fs::write(&path, b"{broken").unwrap();
        std::fs::write(crate::durable::backup_path(&path), vec![0u8; 64]).unwrap();
        let loaded = load_state_from(&path);
        // .bak2 は直前世代（@A のみ）
        assert_eq!(loaded.state.settings.channels.len(), 1);
        assert!(loaded.notice.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn all_corrupt_quarantines_and_starts_empty_without_overwriting() {
        let dir = fresh_dir("allcorrupt");
        let path = dir.join("state.json");
        save_state_to(&path, &state_with_channels(&["@A"])).unwrap();
        std::fs::write(&path, vec![0u8; 32]).unwrap();
        std::fs::write(crate::durable::backup_path(&path), b"nope").unwrap();
        let loaded = load_state_from(&path);
        assert!(loaded.state.settings.channels.is_empty());
        assert!(loaded.notice.is_some());
        // 壊れたファイルは退避済みで、その後の保存でも消えない
        save_state_to(&path, &loaded.state).unwrap();
        let quarantined = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .count();
        assert_eq!(quarantined, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_save_is_refused_when_registered_channels_exist() {
        let dir = fresh_dir("guard");
        let path = dir.join("state.json");
        save_state_to(&path, &state_with_channels(&["@A", "@B"])).unwrap();
        // 空状態の保存は拒否され、ファイルは変わらない
        let err = save_state_to(&path, &PersistedState::default()).unwrap_err();
        assert!(err.contains("消える保存を止めました"));
        assert_eq!(load_state_from(&path).state.settings.channels.len(), 2);
        // 本体が壊れていても .bak に登録があれば空保存は拒否される
        std::fs::write(&path, vec![0u8; 16]).unwrap();
        assert!(save_state_to(&path, &PersistedState::default()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn explicit_delete_all_is_allowed_and_respected() {
        let dir = fresh_dir("deleteall");
        let path = dir.join("state.json");
        save_state_to(&path, &state_with_channels(&["@A"])).unwrap();
        // 明示的な全削除は保存でき、次回読み込みでも空のまま
        // （.bak2 の直前世代から勝手に復活しない）
        save_state_to_inner(&path, &PersistedState::default(), true).unwrap();
        let loaded = load_state_from(&path);
        assert!(loaded.state.settings.channels.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn valid_empty_main_with_nonempty_bak_recovers_channels() {
        // 旧版が空状態で上書きしてしまった後の再現
        let dir = fresh_dir("emptyoverwrite");
        let path = dir.join("state.json");
        save_state_to(&path, &state_with_channels(&["@A", "@B", "@C"])).unwrap();
        // 本体だけ空JSONに差し替える（.bak には登録が残っている）
        std::fs::write(
            &path,
            serde_json::to_string(&PersistedState::default()).unwrap(),
        )
        .unwrap();
        let loaded = load_state_from(&path);
        assert_eq!(loaded.state.settings.channels.len(), 3);
        assert!(loaded.notice.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn encoded_handle_state_migrates_on_load() {
        // 旧版で %E3%82%86... 形で保存されたユーザー名が
        // 読み込み時にデコードされる（v1.3.2）
        let dir = fresh_dir("encoded");
        let path = dir.join("state.json");
        let encoded = "%E3%82%86%E3%82%8B%E8%A8%80%E8%AA%9E%E5%AD%A6%E3%83%A9%E3%82%B8%E3%82%AA";
        let json = format!(
            r#"{{"settings":{{"channels":[
                {{"input":"https://www.youtube.com/@{encoded}","enabled":true,
                  "handle":"@{encoded}","display_name":"ゆる言語学ラジオ",
                  "channel_id":"UCxxxxxxxxxxxxxxxxxxxxxx","avatar_url":"https://example.com/a","banner_url":""}},
                {{"input":"@Android","enabled":false,"handle":"@Android",
                  "display_name":"Android","channel_id":"UCyyyyyyyyyyyyyyyyyyyyyy","avatar_url":"","banner_url":""}}
            ]}}}}"#
        );
        std::fs::write(&path, json).unwrap();
        let loaded = load_state_from(&path);
        assert_eq!(loaded.state.settings.channels.len(), 2);
        assert_eq!(
            loaded.state.settings.channels[0].handle,
            "@ゆる言語学ラジオ"
        );
        assert_eq!(loaded.state.settings.channels[0].input, "@ゆる言語学ラジオ");
        assert_eq!(
            loaded.state.settings.channels[0].display_name,
            "ゆる言語学ラジオ"
        );
        // ASCII側は不変
        assert_eq!(loaded.state.settings.channels[1].handle, "@Android");
        assert!(!loaded.state.settings.channels[1].enabled);
        assert!(loaded.notice.is_some());
        // 読み込みだけでは実ファイルは書き換わらない
        assert!(std::fs::read_to_string(&path).unwrap().contains(encoded));
        // 次回保存でデコード形になる
        save_state_to(&path, &loaded.state).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains(encoded));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn encoded_and_decoded_duplicates_merge() {
        // エンコード形とデコード形の二重登録は、情報の多い方へ統合され
        // 有効状態と取得済み情報が消えない（v1.3.2）
        let encoded = "%E3%82%86%E3%82%8B%E8%A8%80%E8%AA%9E%E5%AD%A6%E3%83%A9%E3%82%B8%E3%82%AA";
        let mut sparse = RegisteredChannel::new(format!("@{encoded}"));
        sparse.handle = format!("@{encoded}");
        sparse.enabled = false;
        let mut rich = RegisteredChannel::new("@ゆる言語学ラジオ".to_string());
        rich.handle = "@ゆる言語学ラジオ".to_string();
        rich.display_name = "ゆる言語学ラジオ".to_string();
        rich.channel_id = "UCxxxxxxxxxxxxxxxxxxxxxx".to_string();
        rich.avatar_url = "https://example.com/avatar".to_string();
        rich.enabled = true;
        let mut state = PersistedState::default();
        state.settings.channels = vec![sparse, rich];
        let notice = migrate_encoded_handles(&mut state);
        assert!(notice.is_some());
        assert_eq!(state.settings.channels.len(), 1);
        let ch = &state.settings.channels[0];
        assert_eq!(ch.handle, "@ゆる言語学ラジオ");
        assert_eq!(ch.display_name, "ゆる言語学ラジオ");
        assert_eq!(ch.channel_id, "UCxxxxxxxxxxxxxxxxxxxxxx");
        assert_eq!(ch.avatar_url, "https://example.com/avatar");
        assert!(ch.enabled);
        // 2回目の移行では変化なし
        assert!(migrate_encoded_handles(&mut state).is_none());
    }

    #[test]
    fn new_and_apply_profile_normalize_handle() {
        let encoded = "%E3%82%86%E3%82%8B%E8%A8%80%E8%AA%9E%E5%AD%A6%E3%83%A9%E3%82%B8%E3%82%AA";
        let mut ch = RegisteredChannel::new(format!("https://www.youtube.com/@{encoded}"));
        assert_eq!(ch.input, "@ゆる言語学ラジオ");
        ch.apply_profile(&crate::ChannelProfile {
            input: format!("@{encoded}"),
            handle: format!("@{encoded}"),
            display_name: encoded.to_string(),
            channel_id: String::new(),
            avatar_url: String::new(),
            banner_url: String::new(),
        });
        assert_eq!(ch.handle, "@ゆる言語学ラジオ");
        assert_eq!(ch.display_name, "ゆる言語学ラジオ");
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
