//! 投稿情報（posts.csv / posts.json）の保存と、日付まわり。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostRecord {
    pub post_id: String,
    /// YouTube表示の投稿日時テキスト（例: "3 days ago" / "2週間前"）
    pub published_text: String,
    /// published_text から推定した投稿日（YYYY-MM-DD、推定できない場合は空）
    pub published_date_approx: String,
    pub post_url: String,
    /// 元のサムネイルURL
    pub source_image_url: String,
    /// `=s0` 化した原寸URL
    pub original_image_url: String,
    /// 保存先（チャンネルフォルダからの相対パス）
    pub saved_path: String,
    /// ダウンロード日時（RFC3339）
    pub downloaded_at: String,
    /// 保存形式（拡張子。v2で追加、v1のposts.jsonには無い）
    #[serde(default)]
    pub saved_format: String,
}

impl PostRecord {
    fn key(&self) -> String {
        // 形式を変えて再実行した場合は別ファイルになるので、保存パス込みで
        // 一意にする（同一形式の再実行では同じパス＝重複行にならない）
        format!(
            "{}|{}|{}",
            self.post_id, self.original_image_url, self.saved_path
        )
    }
}

/// 既存の posts.json を読み、新規レコードをマージして
/// posts.json と posts.csv の両方を書き直す。重複行は作らない。
pub fn merge_and_write(channel_dir: &Path, new_records: &[PostRecord]) -> Result<usize, String> {
    let json_path = channel_dir.join("posts.json");
    let mut map: HashMap<String, PostRecord> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    if let Ok(text) = std::fs::read_to_string(&json_path) {
        if let Ok(existing) = serde_json::from_str::<Vec<PostRecord>>(&text) {
            for rec in existing {
                let k = rec.key();
                if !map.contains_key(&k) {
                    order.push(k.clone());
                }
                map.insert(k, rec);
            }
        }
    }
    for rec in new_records {
        let k = rec.key();
        if !map.contains_key(&k) {
            order.push(k.clone());
        }
        map.insert(k, rec.clone());
    }
    let records: Vec<&PostRecord> = order.iter().filter_map(|k| map.get(k)).collect();

    let json =
        serde_json::to_string_pretty(&records).map_err(|e| format!("posts.json直列化失敗: {e}"))?;
    write_atomic(&json_path, &json)?;
    write_atomic(&channel_dir.join("posts.csv"), &to_csv(&records))?;
    Ok(records.len())
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("{}書き込み失敗: {e}", path.display()))?;
    #[cfg(target_os = "windows")]
    {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("{}置換失敗: {e}", path.display()))
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn to_csv(records: &[&PostRecord]) -> String {
    let mut out = String::from(
        "post_id,published_text,published_date_approx,post_url,source_image_url,original_image_url,saved_path,downloaded_at,saved_format\n",
    );
    for r in records {
        let fields = [
            &r.post_id,
            &r.published_text,
            &r.published_date_approx,
            &r.post_url,
            &r.source_image_url,
            &r.original_image_url,
            &r.saved_path,
            &r.downloaded_at,
            &r.saved_format,
        ];
        out.push_str(
            &fields
                .iter()
                .map(|f| csv_escape(f))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push('\n');
    }
    out
}

/// "3 days ago" / "2週間前" 等の相対表記から投稿日を推定する。
/// YouTubeは絶対日時を返さないため、あくまで近似。
pub fn approx_published_date(published_text: &str) -> Option<String> {
    let days = relative_days_ago(published_text)?;
    let date = chrono::Local::now().date_naive() - chrono::Duration::days(days);
    Some(date.format("%Y-%m-%d").to_string())
}

fn relative_days_ago(text: &str) -> Option<i64> {
    let t = text.trim().to_lowercase();
    // 先頭の数値を取り出す（"3 days ago", "2週間前", "1年前" 等）
    let num_str: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if num_str.is_empty() {
        // 数値なし: "just now" / "たった今" 等
        if t.contains("just now") || t.contains("たった今") || t.contains("秒前") {
            return Some(0);
        }
        return None;
    }
    let n: i64 = num_str.parse().ok()?;
    let unit_days: i64 = if t.contains("year") || t.contains("年前") {
        365
    } else if t.contains("month")
        || t.contains("か月前")
        || t.contains("ヶ月前")
        || t.contains("カ月前")
    {
        30
    } else if t.contains("week") || t.contains("週間前") {
        7
    } else if t.contains("day") || t.contains("日前") {
        1
    } else if t.contains("hour")
        || t.contains("時間前")
        || t.contains("minute")
        || t.contains("分前")
        || t.contains("second")
        || t.contains("秒前")
    {
        0
    } else {
        return None;
    };
    Some(n * unit_days)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(post: &str, url: &str) -> PostRecord {
        PostRecord {
            post_id: post.to_string(),
            published_text: "3 days ago".to_string(),
            published_date_approx: "2026-12-11".to_string(),
            post_url: format!("https://www.youtube.com/post/{post}"),
            source_image_url: format!("{url}=s640-nd"),
            original_image_url: format!("{url}=s0"),
            saved_path: format!("2026-12-11_{post}/img.jpg"),
            downloaded_at: "2026-12-14T09:00:00+09:00".to_string(),
            saved_format: "jpg".to_string(),
        }
    }

    #[test]
    fn merge_dedupes_rows() {
        let dir = std::env::temp_dir().join(format!("ycd-meta-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = rec("UgkxA", "https://yt3.ggpht.com/aaa");
        let b = rec("UgkxB", "https://yt3.ggpht.com/bbb");
        assert_eq!(merge_and_write(&dir, &[a.clone(), b.clone()]).unwrap(), 2);
        // 再実行で同じものを渡しても増えない
        assert_eq!(merge_and_write(&dir, &[a, b]).unwrap(), 2);
        let csv = std::fs::read_to_string(dir.join("posts.csv")).unwrap();
        assert_eq!(csv.lines().count(), 3); // header + 2
        assert!(csv.contains("https://www.youtube.com/post/UgkxA"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_dates() {
        assert_eq!(relative_days_ago("3 days ago"), Some(3));
        assert_eq!(relative_days_ago("2週間前"), Some(14));
        assert_eq!(relative_days_ago("1年前"), Some(365));
        assert_eq!(relative_days_ago("5 hours ago"), Some(0));
        assert_eq!(relative_days_ago("3か月前"), Some(90));
        assert_eq!(relative_days_ago(""), None);
        assert!(approx_published_date("3 days ago").is_some());
    }
}
