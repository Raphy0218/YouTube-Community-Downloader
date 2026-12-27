//! YouTube投稿タブの取得。
//!
//! ブラウザを自動スクロールする代わりに、投稿タブページの
//! `ytInitialData`（1ページ目）と、YouTube内部API（Innertube）の
//! browse + continuation token を辿ることで、スクロールで読み込まれる
//! 投稿を最後（初期の投稿）まで列挙する。公開投稿はログイン不要。

use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

use crate::urlx::{
    canonical_channel_input, channel_posts_url, decode_display_text, normalize_handle,
    to_original_size,
};
use crate::Event;

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// ページHTMLから取れなかった場合のフォールバック（YouTube Webの公開キー）。
const FALLBACK_API_KEY: &str = "AIzaSyAO_FJ2SlqU8Q4STEHLGCilw_Y9_11qcW8";
const FALLBACK_CLIENT_VERSION: &str = "2.20240101.00.00";

#[derive(Debug, Clone)]
pub struct PostImage {
    pub post_id: String,
    /// 投稿内での連番（1始まり）
    pub index_in_post: usize,
    /// 投稿内の画像総数（1枚投稿は投稿フォルダを作らずチャンネル直下に保存）
    pub images_in_post: usize,
    /// 元のサムネイルURL
    pub source_url: String,
    /// `=s0` 化した原寸URL
    pub original_url: String,
    /// 投稿日時テキスト（例: "3 days ago"）
    pub published_text: String,
}

#[derive(Debug, Clone, Default)]
pub struct ChannelInfo {
    pub name: String,
    pub id: String,
    /// ユーザー名（@handle。v1.3.0）
    pub handle: String,
    /// アイコン（アバター）画像URL（v1.3.0）
    pub avatar_url: String,
    /// ヘッダー（バナー）画像URL（v1.3.0）
    pub banner_url: String,
}

impl ChannelInfo {
    /// 登録チャンネル保存用のプロフィールへ変換する。
    pub fn profile(&self, input: &str) -> crate::ChannelProfile {
        crate::ChannelProfile {
            input: canonical_channel_input(input),
            handle: normalize_handle(&self.handle),
            display_name: decode_display_text(&self.name),
            channel_id: self.id.clone(),
            avatar_url: self.avatar_url.clone(),
            banner_url: self.banner_url.clone(),
        }
    }
}

pub fn build_client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| format!("HTTPクライアント作成失敗: {e}"))
}

fn apply_cookie(
    mut req: reqwest::blocking::RequestBuilder,
    cookie: Option<&str>,
) -> reqwest::blocking::RequestBuilder {
    match cookie {
        Some(c) if !c.trim().is_empty() => req = req.header("Cookie", c.trim()),
        // 同意画面（EU向け）を回避するための定番Cookie
        _ => req = req.header("Cookie", "CONSENT=YES+cb"),
    }
    req
}

fn fetch_text(
    client: &reqwest::blocking::Client,
    url: &str,
    cookie: Option<&str>,
) -> Result<String, String> {
    let mut last_err = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(2 * attempt));
        }
        let req = apply_cookie(client.get(url), cookie).header("Accept-Language", "ja,en;q=0.8");
        match req.send() {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    return resp.text().map_err(|e| format!("ページ読み込み失敗: {e}"));
                }
                last_err = format!("HTTP {status}");
                if status.as_u16() == 404 {
                    return Err(format!("チャンネルが見つかりません（404）: {url}"));
                }
                if status.as_u16() == 429 || status.as_u16() == 403 {
                    std::thread::sleep(Duration::from_secs(10));
                }
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(format!("ページ取得失敗: {last_err}"))
}

fn fetch_continuation(
    client: &reqwest::blocking::Client,
    api_key: &str,
    client_version: &str,
    token: &str,
    cookie: Option<&str>,
) -> Result<Value, String> {
    let url = format!("https://www.youtube.com/youtubei/v1/browse?key={api_key}&prettyPrint=false");
    let body = serde_json::json!({
        "context": {
            "client": {
                "clientName": "WEB",
                "clientVersion": client_version,
                "hl": "ja",
                "gl": "JP"
            }
        },
        "continuation": token
    });
    let mut last_err = String::new();
    for attempt in 0..3u64 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(2 * attempt));
        }
        let req = apply_cookie(client.post(&url), cookie)
            .header("Content-Type", "application/json")
            .header("Accept-Language", "ja,en;q=0.8")
            .json(&body);
        match req.send() {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    return resp
                        .json::<Value>()
                        .map_err(|e| format!("continuation応答の解析失敗: {e}"));
                }
                last_err = format!("HTTP {status}");
                if status.as_u16() == 429 || status.as_u16() == 403 {
                    std::thread::sleep(Duration::from_secs(10));
                }
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(format!("continuation取得失敗: {last_err}"))
}

/// `var ytInitialData = {...};` のJSON部分を取り出す。
fn extract_initial_data(html: &str) -> Option<Value> {
    let marker = "var ytInitialData = ";
    let start = html.find(marker)? + marker.len();
    let mut stream = serde_json::Deserializer::from_str(&html[start..]).into_iter::<Value>();
    stream.next()?.ok()
}

/// ytcfg内の `"KEY":"value"` を取り出す。
fn extract_cfg(html: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":\"");
    let start = html.find(&pat)? + pat.len();
    let end = html[start..].find('"')? + start;
    Some(html[start..end].to_string())
}

fn channel_info(data: &Value, input: &str) -> ChannelInfo {
    let meta = data
        .get("metadata")
        .and_then(|m| m.get("channelMetadataRenderer"));
    let header = data.get("header").cloned().unwrap_or(Value::Null);
    let name = meta
        .and_then(|m| m.get("title"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| {
            header
                .get("pageHeaderRenderer")
                .and_then(|h| h.get("pageTitle"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
        })
        .or_else(|| find_first_string(&header, "title"))
        .map(|name| decode_display_text(&name))
        .unwrap_or_else(|| canonical_channel_input(input));
    let id = meta
        .and_then(|m| m.get("externalId"))
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_default();
    ChannelInfo {
        name,
        id,
        handle: extract_handle(data, &header, meta),
        avatar_url: extract_avatar_url(&header, meta),
        banner_url: extract_banner_url(&header),
    }
}

/// thumbnails / sources 配列から最大幅のURLを取り出す。
fn best_image_url(images: Option<&Vec<Value>>) -> Option<String> {
    let images = images?;
    images
        .iter()
        .max_by_key(|t| t.get("width").and_then(|w| w.as_u64()).unwrap_or(0))
        .and_then(|t| t.get("url"))
        .and_then(|u| u.as_str())
        .map(|u| {
            if let Some(rest) = u.strip_prefix("//") {
                format!("https://{rest}")
            } else {
                u.to_string()
            }
        })
}

fn thumbnails_of(value: Option<&Value>) -> Option<String> {
    best_image_url(
        value
            .and_then(|v| v.get("thumbnails"))
            .and_then(|t| t.as_array()),
    )
}

fn sources_of(value: Option<&Value>) -> Option<String> {
    best_image_url(
        value
            .and_then(|v| v.get("sources"))
            .and_then(|t| t.as_array()),
    )
}

/// ユーザー名（@handle）を取り出す。
/// 優先順: metadataのownerUrls/vanityChannelUrl → microformatの
/// urlCanonical → ヘッダーのcontentMetadataViewModel（@handle表示）→
/// 旧c4ヘッダーのchannelHandleText → microformatのtwitterSiteHandle。
///
/// URL由来のハンドルは日本語等だとパーセントエンコード形
/// （`@%E3%82%86...`）で返るため、どの経路でもデコードして返す（v1.3.2）。
fn extract_handle(data: &Value, header: &Value, meta: Option<&Value>) -> String {
    let mut urls: Vec<String> = Vec::new();
    if let Some(meta) = meta {
        if let Some(owner_urls) = meta.get("ownerUrls").and_then(|v| v.as_array()) {
            urls.extend(
                owner_urls
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string)),
            );
        }
        if let Some(vanity) = meta.get("vanityChannelUrl").and_then(|v| v.as_str()) {
            urls.push(vanity.to_string());
        }
    }
    if let Some(canonical) = data
        .get("microformat")
        .and_then(|m| m.get("microformatDataRenderer"))
        .and_then(|m| m.get("urlCanonical"))
        .and_then(|v| v.as_str())
    {
        urls.push(canonical.to_string());
    }
    for url in &urls {
        if let Some(pos) = url.find("/@") {
            let handle: String = url[pos + 2..]
                .chars()
                .take_while(|c| !matches!(c, '/' | '?' | '#'))
                .collect();
            if !handle.is_empty() {
                return normalize_handle(&handle);
            }
        }
    }
    // 新ヘッダー: contentMetadataViewModel の metadataParts 先頭が @handle
    for vm in collect_by_key(header, "contentMetadataViewModel") {
        if let Some(rows) = vm.get("metadataRows").and_then(|r| r.as_array()) {
            for row in rows {
                if let Some(parts) = row.get("metadataParts").and_then(|p| p.as_array()) {
                    for part in parts {
                        if let Some(content) = part
                            .get("text")
                            .and_then(|t| t.get("content"))
                            .and_then(|c| c.as_str())
                        {
                            let content = content.trim();
                            if content.starts_with('@') && !content.contains(char::is_whitespace) {
                                return normalize_handle(content);
                            }
                        }
                    }
                }
            }
        }
    }
    // 旧ヘッダー: channelHandleText（runs / simpleText）
    for handle_text in collect_by_key(header, "channelHandleText") {
        if let Some(runs) = handle_text.get("runs").and_then(|r| r.as_array()) {
            let text: String = runs
                .iter()
                .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
                .collect();
            let text = text.trim();
            if text.starts_with('@') {
                return normalize_handle(text);
            }
        }
        if let Some(s) = handle_text.get("simpleText").and_then(|v| v.as_str()) {
            let s = s.trim();
            if s.starts_with('@') {
                return normalize_handle(s);
            }
        }
    }
    if let Some(handle) = data
        .get("microformat")
        .and_then(|m| m.get("microformatDataRenderer"))
        .and_then(|m| m.get("twitterSiteHandle"))
        .and_then(|v| v.as_str())
    {
        let handle = handle.trim();
        if handle.starts_with('@') {
            return normalize_handle(handle);
        }
    }
    String::new()
}

/// アイコン（アバター）URL。metadataのavatar（最大900px）を優先し、
/// 無ければヘッダーのdecoratedAvatarViewModel / 旧c4のavatarを使う。
fn extract_avatar_url(header: &Value, meta: Option<&Value>) -> String {
    if let Some(url) = thumbnails_of(meta.and_then(|m| m.get("avatar"))) {
        return url;
    }
    for vm in collect_by_key(header, "avatarViewModel") {
        if let Some(url) = sources_of(vm.get("image")) {
            return url;
        }
    }
    for c4 in collect_by_key(header, "c4TabbedHeaderRenderer") {
        if let Some(url) = thumbnails_of(c4.get("avatar")) {
            return url;
        }
    }
    String::new()
}

/// ヘッダー（バナー）URL。新ヘッダーのimageBannerViewModelを優先し、
/// 無ければ旧c4ヘッダーのbannerを使う。無いチャンネルは空文字。
fn extract_banner_url(header: &Value) -> String {
    for vm in collect_by_key(header, "imageBannerViewModel") {
        if let Some(url) = sources_of(vm.get("image")) {
            return url;
        }
    }
    for c4 in collect_by_key(header, "c4TabbedHeaderRenderer") {
        if let Some(url) = thumbnails_of(c4.get("banner")) {
            return url;
        }
        if let Some(url) = thumbnails_of(c4.get("tvBanner")) {
            return url;
        }
    }
    String::new()
}

/// チャンネル情報だけを取得する（登録チャンネルの補完用、v1.3.0）。
/// 投稿タブの有無に関わらず取れるよう、チャンネルのトップページを見る。
pub fn fetch_channel_profile(
    input: &str,
    cookie: Option<&str>,
) -> Result<crate::ChannelProfile, String> {
    let posts_url = channel_posts_url(input)?;
    let home_url = posts_url
        .strip_suffix("/posts")
        .unwrap_or(&posts_url)
        .to_string();
    let client = build_client()?;
    let html = fetch_text(&client, &home_url, cookie)?;
    let data =
        extract_initial_data(&html).ok_or_else(|| "ytInitialDataが見つかりません".to_string())?;
    let info = channel_info(&data, input);
    if info.id.is_empty() && info.handle.is_empty() {
        return Err(format!("チャンネル情報を取得できませんでした: {input}"));
    }
    Ok(info.profile(input))
}

/// 選択中タブが投稿タブかどうか（URLが /posts か /community で終わるか）。
/// タブ情報が取れない場合は、投稿が1件でもあれば true とみなす。
fn has_posts_tab(data: &Value) -> bool {
    let tabs = collect_by_key(data, "tabRenderer");
    for tab in &tabs {
        let selected = tab
            .get("selected")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if selected {
            let url = tab
                .get("endpoint")
                .and_then(|e| e.get("commandMetadata"))
                .and_then(|c| c.get("webCommandMetadata"))
                .and_then(|w| w.get("url"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            return url.ends_with("/posts") || url.ends_with("/community");
        }
    }
    let contents = data.get("contents").cloned().unwrap_or(Value::Null);
    !collect_by_key(&contents, "backstagePostThreadRenderer").is_empty()
}

/// 1投稿スレッドから添付画像だけを抽出する。
/// チャンネルアバター等は backstageImageRenderer の外にあるので拾わない。
/// 複数枚投稿（postMultiImageRenderer）や共有投稿（sharedPostRenderer）も
/// 再帰走査で内側の backstageImageRenderer を拾える。
fn extract_post_images(thread: &Value, out: &mut Vec<PostImage>, seen: &mut HashSet<String>) {
    let post_id = find_first_string(thread, "postId").unwrap_or_else(|| "post".to_string());
    let published_text = extract_published_text(thread);
    let renderers = collect_by_key(thread, "backstageImageRenderer");
    let start = out.len();
    let mut idx = 0usize;
    for r in &renderers {
        let Some(thumbs) = r
            .get("image")
            .and_then(|i| i.get("thumbnails"))
            .and_then(|t| t.as_array())
        else {
            continue;
        };
        // 最大サイズのサムネイルURLを基準にする
        let best = thumbs
            .iter()
            .max_by_key(|t| t.get("width").and_then(|w| w.as_u64()).unwrap_or(0));
        let Some(url) = best.and_then(|t| t.get("url")).and_then(|u| u.as_str()) else {
            continue;
        };
        let original = to_original_size(url);
        if !seen.insert(original.clone()) {
            continue;
        }
        idx += 1;
        out.push(PostImage {
            post_id: post_id.clone(),
            index_in_post: idx,
            images_in_post: 0, // 抽出後に総数で上書きする
            source_url: url.to_string(),
            original_url: original,
            published_text: published_text.clone(),
        });
    }
    let total = out.len() - start;
    for image in &mut out[start..] {
        image.images_in_post = total;
    }
}

/// publishedTimeText の runs を連結して取り出す。
fn extract_published_text(thread: &Value) -> String {
    for ptt in collect_by_key(thread, "publishedTimeText") {
        if let Some(runs) = ptt.get("runs").and_then(|r| r.as_array()) {
            let text: String = runs
                .iter()
                .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
                .collect();
            if !text.is_empty() {
                return text;
            }
        }
        if let Some(s) = ptt.get("simpleText").and_then(|v| v.as_str()) {
            return s.to_string();
        }
    }
    String::new()
}

/// 1ページ分の投稿と次ページtoken。
#[derive(Debug)]
pub struct Page {
    pub post_ids: Vec<String>,
    pub images: Vec<PostImage>,
    pub next_token: Option<String>,
}

/// チャンネルの投稿タブ取得セッション（再開時にtokenから続けられる）。
pub struct ChannelSession {
    pub info: ChannelInfo,
    api_key: String,
    client_version: String,
    first_page: Option<Page>,
}

impl ChannelSession {
    /// 投稿タブの1ページ目を取得する。
    pub fn open(
        client: &reqwest::blocking::Client,
        input: &str,
        cookie: Option<&str>,
        emit: &dyn Fn(Event),
    ) -> Result<Self, String> {
        let posts_url = channel_posts_url(input)?;
        emit(Event::Log(format!("投稿タブ取得: {posts_url}")));
        let html = fetch_text(client, &posts_url, cookie)?;
        let data = extract_initial_data(&html).ok_or_else(|| {
            "ytInitialDataが見つかりません（同意画面/ログイン壁/仕様変更の可能性）".to_string()
        })?;
        let api_key =
            extract_cfg(&html, "INNERTUBE_API_KEY").unwrap_or_else(|| FALLBACK_API_KEY.to_string());
        let client_version = extract_cfg(&html, "INNERTUBE_CONTEXT_CLIENT_VERSION")
            .unwrap_or_else(|| FALLBACK_CLIENT_VERSION.to_string());
        let info = channel_info(&data, input);
        if !has_posts_tab(&data) {
            return Err(format!(
                "「{}」に投稿（コミュニティ）タブが見つかりません",
                info.name
            ));
        }
        let contents = data.get("contents").cloned().unwrap_or(Value::Null);
        let first_page = page_from_value(&contents, &HashSet::new());
        Ok(Self {
            info,
            api_key,
            client_version,
            first_page: Some(first_page),
        })
    }

    pub fn take_first_page(&mut self) -> Option<Page> {
        self.first_page.take()
    }

    /// continuation token から次ページを取得する（再開時もこれを使う）。
    pub fn fetch_page(
        &self,
        client: &reqwest::blocking::Client,
        token: &str,
        cookie: Option<&str>,
        seen_tokens: &HashSet<String>,
    ) -> Result<Page, String> {
        let value = fetch_continuation(client, &self.api_key, &self.client_version, token, cookie)?;
        Ok(page_from_value(&value, seen_tokens))
    }

    /// tokenだけから再開するためのセッション（チャンネル情報は状態から復元）。
    /// APIキー等は投稿タブページを再取得して得るが、投稿の再列挙はしない。
    pub fn reopen_for_resume(
        client: &reqwest::blocking::Client,
        input: &str,
        info: ChannelInfo,
        cookie: Option<&str>,
        emit: &dyn Fn(Event),
    ) -> Result<Self, String> {
        let mut session = Self::open(client, input, cookie, emit)?;
        // 名前・IDは状態側を正とし、プロフィール項目は取得した方を使う
        let fetched = session.info.clone();
        session.info = info;
        if session.info.handle.is_empty() {
            session.info.handle = fetched.handle;
        }
        if session.info.avatar_url.is_empty() {
            session.info.avatar_url = fetched.avatar_url;
        }
        if session.info.banner_url.is_empty() {
            session.info.banner_url = fetched.banner_url;
        }
        session.first_page = None;
        Ok(session)
    }
}

fn page_from_value(value: &Value, seen_tokens: &HashSet<String>) -> Page {
    let threads = collect_by_key(value, "backstagePostThreadRenderer");
    let mut post_ids = Vec::new();
    let mut images = Vec::new();
    let mut seen_urls = HashSet::new();
    for thread in &threads {
        if let Some(id) = find_first_string(thread, "postId") {
            post_ids.push(id);
        }
        extract_post_images(thread, &mut images, &mut seen_urls);
    }
    let next_token = collect_by_key(value, "continuationItemRenderer")
        .iter()
        .filter_map(|c| {
            c.get("continuationEndpoint")?
                .get("continuationCommand")?
                .get("token")?
                .as_str()
                .map(str::to_string)
        })
        .find(|t| !seen_tokens.contains(t));
    Page {
        post_ids,
        images,
        next_token,
    }
}

/// 指定キーの値を再帰的に集める。
pub fn collect_by_key<'a>(value: &'a Value, key: &str) -> Vec<&'a Value> {
    let mut out = Vec::new();
    collect_inner(value, key, &mut out);
    out
}

fn collect_inner<'a>(value: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            if let Some(v) = map.get(key) {
                out.push(v);
            }
            for v in map.values() {
                collect_inner(v, key, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_inner(v, key, out);
            }
        }
        _ => {}
    }
}

fn find_first_string(value: &Value, key: &str) -> Option<String> {
    match value {
        Value::Object(map) => {
            if let Some(s) = map.get(key).and_then(|v| v.as_str()) {
                return Some(s.to_string());
            }
            map.values().find_map(|v| find_first_string(v, key))
        }
        Value::Array(arr) => arr.iter().find_map(|v| find_first_string(v, key)),
        _ => None,
    }
}

/// アカウントタブの「接続テスト」用（v6）。
/// Cookie付きでYouTubeトップにアクセスし、接続できたかと、
/// ページ内にログイン状態らしい印（"LOGGED_IN":true）があるかを返す。
/// 印が無くてもセッション失効と断定はできないため、呼び出し側で
/// その旨を添えて表示すること。
pub fn test_cookie_connection(cookie: &str) -> Result<bool, String> {
    let client = build_client()?;
    let resp = apply_cookie(client.get("https://www.youtube.com/"), Some(cookie))
        .header("Accept-Language", "ja,en;q=0.8")
        .send()
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("HTTP {status}"));
    }
    let body = resp.text().map_err(|e| e.to_string())?;
    Ok(body.contains("\"LOGGED_IN\":true"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_images_only_from_attachment() {
        let thread = serde_json::json!({
            "post": {"backstagePostRenderer": {
                "postId": "UgkxTEST123",
                "authorThumbnail": {"thumbnails": [
                    {"url": "//yt3.googleusercontent.com/avatar=s76-c-k", "width": 76}
                ]},
                "backstageAttachment": {"postMultiImageRenderer": {"images": [
                    {"backstageImageRenderer": {"image": {"thumbnails": [
                        {"url": "https://yt3.ggpht.com/aaa=s288-c-nd", "width": 288},
                        {"url": "https://yt3.ggpht.com/aaa=s640-c-nd", "width": 640}
                    ]}}},
                    {"backstageImageRenderer": {"image": {"thumbnails": [
                        {"url": "https://yt3.ggpht.com/bbb=s640-c-nd", "width": 640}
                    ]}}}
                ]}}
            }}
        });
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        extract_post_images(&thread, &mut out, &mut seen);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].post_id, "UgkxTEST123");
        assert_eq!(out[0].original_url, "https://yt3.ggpht.com/aaa=s0");
        assert_eq!(out[1].index_in_post, 2);
        assert_eq!(out[0].images_in_post, 2);
        assert_eq!(out[1].images_in_post, 2);
        // 重複は除外
        extract_post_images(&thread, &mut out, &mut seen);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn extract_profile_from_page_header() {
        // 現在のYouTubeチャンネルページ形式（pageHeaderViewModel）
        let data = serde_json::json!({
            "metadata": {"channelMetadataRenderer": {
                "title": "YouTube",
                "externalId": "UCBR8-60-B28hp2BmDPdntcQ",
                "ownerUrls": ["http://www.youtube.com/@YouTube"],
                "avatar": {"thumbnails": [
                    {"url": "https://yt3.googleusercontent.com/ava=s900-c-k", "width": 900, "height": 900}
                ]}
            }},
            "header": {"pageHeaderRenderer": {
                "pageTitle": "YouTube",
                "content": {"pageHeaderViewModel": {
                    "image": {"decoratedAvatarViewModel": {"avatar": {"avatarViewModel": {
                        "image": {"sources": [
                            {"url": "https://yt3.googleusercontent.com/ava=s72-c-k", "width": 72},
                            {"url": "https://yt3.googleusercontent.com/ava=s160-c-k", "width": 160}
                        ]}
                    }}}},
                    "metadata": {"contentMetadataViewModel": {"metadataRows": [
                        {"metadataParts": [{"text": {"content": "@YouTube"}}]}
                    ]}},
                    "banner": {"imageBannerViewModel": {"image": {"sources": [
                        {"url": "https://yt3.googleusercontent.com/ban=w1060-fcrop64", "width": 1060},
                        {"url": "https://yt3.googleusercontent.com/ban=w2560-fcrop64", "width": 2560}
                    ]}}}
                }}
            }}
        });
        let info = channel_info(&data, "@YouTube");
        assert_eq!(info.name, "YouTube");
        assert_eq!(info.id, "UCBR8-60-B28hp2BmDPdntcQ");
        assert_eq!(info.handle, "@YouTube");
        // アイコンはmetadataの最大サイズを優先
        assert_eq!(
            info.avatar_url,
            "https://yt3.googleusercontent.com/ava=s900-c-k"
        );
        // ヘッダーは最大幅
        assert_eq!(
            info.banner_url,
            "https://yt3.googleusercontent.com/ban=w2560-fcrop64"
        );
        let profile = info.profile("@YouTube");
        assert_eq!(profile.display_name, "YouTube");
        assert_eq!(profile.channel_id, "UCBR8-60-B28hp2BmDPdntcQ");
    }

    #[test]
    fn extract_profile_from_legacy_c4_header() {
        // 旧形式（c4TabbedHeaderRenderer）でも取れること
        let data = serde_json::json!({
            "metadata": {"channelMetadataRenderer": {
                "title": "Android",
                "externalId": "UCMMZF_8u6HkZ8-1x9K4qQVQ"
            }},
            "header": {"c4TabbedHeaderRenderer": {
                "title": "Android",
                "channelHandleText": {"runs": [{"text": "@Android"}]},
                "avatar": {"thumbnails": [
                    {"url": "//yt3.googleusercontent.com/ava=s88-c-k", "width": 88}
                ]},
                "banner": {"thumbnails": [
                    {"url": "https://yt3.googleusercontent.com/ban=w1280", "width": 1280}
                ]}
            }}
        });
        let info = channel_info(&data, "UCMMZF_8u6HkZ8-1x9K4qQVQ");
        assert_eq!(info.name, "Android");
        assert_eq!(info.handle, "@Android");
        assert_eq!(
            info.avatar_url,
            "https://yt3.googleusercontent.com/ava=s88-c-k"
        );
        assert_eq!(
            info.banner_url,
            "https://yt3.googleusercontent.com/ban=w1280"
        );
    }

    #[test]
    fn extract_japanese_handle_from_encoded_urls() {
        // ownerUrls / vanityChannelUrl / urlCanonical が
        // パーセントエンコード形でもデコードして返す（v1.3.2）
        let encoded = "%E3%82%86%E3%82%8B%E8%A8%80%E8%AA%9E%E5%AD%A6%E3%83%A9%E3%82%B8%E3%82%AA";
        let data = serde_json::json!({
            "metadata": {"channelMetadataRenderer": {
                "title": "ゆる言語学ラジオ",
                "externalId": "UCxxxxxxxxxxxxxxxxxxxxxx",
                "ownerUrls": [format!("http://www.youtube.com/@{encoded}")],
                "vanityChannelUrl": format!("http://www.youtube.com/@{encoded}")
            }},
            "microformat": {"microformatDataRenderer": {
                "urlCanonical": format!("https://www.youtube.com/@{encoded}")
            }},
            "header": {}
        });
        let info = channel_info(&data, "@ゆる言語学ラジオ");
        assert_eq!(info.handle, "@ゆる言語学ラジオ");
        assert_eq!(info.name, "ゆる言語学ラジオ");
        let profile = info.profile(&format!("https://www.youtube.com/@{encoded}"));
        assert_eq!(profile.handle, "@ゆる言語学ラジオ");
        assert_eq!(profile.input, "@ゆる言語学ラジオ");
        assert_eq!(profile.display_name, "ゆる言語学ラジオ");

        // urlCanonical だけでも取れる
        let data2 = serde_json::json!({
            "microformat": {"microformatDataRenderer": {
                "urlCanonical": format!("https://www.youtube.com/@{encoded}")
            }},
            "header": {}
        });
        assert_eq!(
            channel_info(&data2, "UCxxxxxxxxxxxxxxxxxxxxxx").handle,
            "@ゆる言語学ラジオ"
        );
    }

    #[test]
    fn extract_initial_data_from_html() {
        let html = r#"<script>var ytInitialData = {"a":{"b":1}};</script>"#;
        let v = extract_initial_data(html).unwrap();
        assert_eq!(v["a"]["b"], 1);
    }
}
