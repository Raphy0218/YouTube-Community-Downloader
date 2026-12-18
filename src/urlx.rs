//! URL変換まわり: 画像URLの原寸化と、チャンネル入力の正規化。

/// yt3.ggpht.com 等のサムネイルURLからサイズ指定以降を切り落とし、
/// `=s0`（原寸）を付けたURLを返す。
///
/// 例: `https://yt3.ggpht.com/xxx=s640-c-fcrop64=1,0000-rw-nd-v1`
///   -> `https://yt3.ggpht.com/xxx=s0`
///
/// サイズ指定パターン（`=s<数字>` または `=w<数字>` で、数字の直後が
/// `-` か文字列末尾）にマッチした場合のみ置換する。URL本体中の
/// 無関係な `=` を誤って切らないため、条件を満たす最後の出現を使う。
pub fn to_original_size(url: &str) -> String {
    let url = if let Some(rest) = url.strip_prefix("//") {
        format!("https://{rest}")
    } else {
        url.to_string()
    };
    let bytes = url.as_bytes();
    let mut found: Option<usize> = None;
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'='
            && (bytes[i + 1] == b's' || bytes[i + 1] == b'w')
            && bytes[i + 2].is_ascii_digit()
        {
            // 数字列の終わりを確認
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j == bytes.len() || bytes[j] == b'-' {
                found = Some(i);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    match found {
        Some(pos) => format!("{}=s0", &url[..pos]),
        None => url,
    }
}

/// 画像URLのパス末尾（画像ID部分）から、ファイル名に使える短い識別子を作る。
pub fn image_id_slug(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let last = path.rsplit('/').next().unwrap_or("");
    let base = last.split('=').next().unwrap_or(last);
    let slug: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(24)
        .collect();
    if slug.is_empty() {
        "image".to_string()
    } else {
        slug
    }
}

/// チャンネル入力を投稿タブURLへ正規化する。
///
/// 対応形式:
/// - `@handle`
/// - `UC...`（チャンネルID、24文字）
/// - `handle`（@なしの単語はハンドルとして扱う）
/// - `https://www.youtube.com/@handle` / `.../@handle/posts` / `.../@handle/community`
/// - `https://www.youtube.com/channel/UC...`
/// - `https://www.youtube.com/c/name` / `.../user/name`
/// - スキームなしの `www.youtube.com/@handle`
pub fn channel_posts_url(input: &str) -> Result<String, String> {
    let s = input.trim().trim_end_matches('/');
    if s.is_empty() {
        return Err("チャンネルが空です".to_string());
    }

    // URL形式かどうか判定してパス部分を取り出す
    let path: Option<String> = if let Some(rest) = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
    {
        let (host, p) = match rest.split_once('/') {
            Some((h, p)) => (h, format!("/{p}")),
            None => (rest, "/".to_string()),
        };
        if !host.ends_with("youtube.com") {
            return Err(format!("YouTubeのURLではありません: {input}"));
        }
        Some(p)
    } else if s.starts_with("www.youtube.com/") || s.starts_with("youtube.com/") {
        Some(format!("/{}", s.split_once('/').unwrap().1))
    } else {
        None
    };

    if let Some(path) = path {
        let path = path.split(['?', '#']).next().unwrap_or(&path);
        let segs: Vec<&str> = path.split('/').filter(|x| !x.is_empty()).collect();
        return match segs.as_slice() {
            [h, ..] if h.starts_with('@') && valid_handle(&h[1..]) => {
                Ok(format!("https://www.youtube.com/{h}/posts"))
            }
            ["channel", id, ..] if valid_channel_id(id) => {
                Ok(format!("https://www.youtube.com/channel/{id}/posts"))
            }
            ["c", name, ..] if valid_handle(name) => {
                Ok(format!("https://www.youtube.com/c/{name}/posts"))
            }
            ["user", name, ..] if valid_handle(name) => {
                Ok(format!("https://www.youtube.com/user/{name}/posts"))
            }
            _ => Err(format!(
                "チャンネルURLとして解釈できません: {input}（@ハンドル / チャンネルURL / UC… のIDを指定してください）"
            )),
        };
    }

    if let Some(h) = s.strip_prefix('@') {
        if valid_handle(h) {
            return Ok(format!("https://www.youtube.com/@{h}/posts"));
        }
        return Err(format!("ハンドルが不正です: {input}"));
    }
    if valid_channel_id(s) {
        return Ok(format!("https://www.youtube.com/channel/{s}/posts"));
    }
    if valid_handle(s) && !s.contains([' ', '/', '\\']) {
        return Ok(format!("https://www.youtube.com/@{s}/posts"));
    }
    Err(format!("チャンネルとして解釈できません: {input}"))
}

fn valid_handle(h: &str) -> bool {
    !h.is_empty()
        && h.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '・'))
}

fn valid_channel_id(id: &str) -> bool {
    id.len() == 24
        && id.starts_with("UC")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// フォルダ名等に使えない文字を置換する（Windows向け）。
pub fn sanitize_filename(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || (c as u32) < 0x20
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    while out.ends_with([' ', '.']) {
        out.pop();
    }
    if out.is_empty() {
        out = "channel".to_string();
    }
    // Windowsの予約名を回避
    let upper = out.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        out.push('_');
    }
    out.chars().take(80).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_from_request() {
        let src = "https://yt3.ggpht.com/5G-FpOelC8nnHX0DjTIfQkwLgUW6HH3-z1BOYQdjtd62hdG1AmiQvQE6ypP0FV39aEBYncg3jEX-=s640-c-fcrop64=1,000024c8ffffdb37-rw-nd-v1";
        assert_eq!(
            to_original_size(src),
            "https://yt3.ggpht.com/5G-FpOelC8nnHX0DjTIfQkwLgUW6HH3-z1BOYQdjtd62hdG1AmiQvQE6ypP0FV39aEBYncg3jEX-=s0"
        );
    }

    #[test]
    fn width_form() {
        assert_eq!(
            to_original_size("https://yt3.ggpht.com/abc=w640-h480-c-k-nd"),
            "https://yt3.ggpht.com/abc=s0"
        );
    }

    #[test]
    fn already_s0_and_no_size() {
        assert_eq!(
            to_original_size("https://yt3.ggpht.com/abc=s0"),
            "https://yt3.ggpht.com/abc=s0"
        );
        assert_eq!(
            to_original_size("https://yt3.ggpht.com/abc"),
            "https://yt3.ggpht.com/abc"
        );
    }

    #[test]
    fn protocol_relative() {
        assert_eq!(
            to_original_size("//yt3.googleusercontent.com/abc=s76-c-k"),
            "https://yt3.googleusercontent.com/abc=s0"
        );
    }

    #[test]
    fn equals_in_id_not_cut() {
        // 本体中の "=x" や "=1," はサイズ指定ではないので切らない
        let src = "https://yt3.ggpht.com/ab=cd=s288-c-fcrop64=1,0000-nd";
        assert_eq!(to_original_size(src), "https://yt3.ggpht.com/ab=cd=s0");
    }

    #[test]
    fn channel_inputs() {
        assert_eq!(
            channel_posts_url("@YouTube").unwrap(),
            "https://www.youtube.com/@YouTube/posts"
        );
        assert_eq!(
            channel_posts_url("https://www.youtube.com/@YouTube/community").unwrap(),
            "https://www.youtube.com/@YouTube/posts"
        );
        assert_eq!(
            channel_posts_url("https://www.youtube.com/channel/UCBR8-60-B28hp2BmDPdntcQ").unwrap(),
            "https://www.youtube.com/channel/UCBR8-60-B28hp2BmDPdntcQ/posts"
        );
        assert_eq!(
            channel_posts_url("UCBR8-60-B28hp2BmDPdntcQ").unwrap(),
            "https://www.youtube.com/channel/UCBR8-60-B28hp2BmDPdntcQ/posts"
        );
        assert_eq!(
            channel_posts_url("https://www.youtube.com/c/SomeName/videos").unwrap(),
            "https://www.youtube.com/c/SomeName/posts"
        );
        assert!(channel_posts_url("https://example.com/@x").is_err());
        assert!(channel_posts_url("https://www.youtube.com/watch?v=abc").is_err());
        assert!(channel_posts_url("").is_err());
    }

    #[test]
    fn sanitize() {
        assert_eq!(sanitize_filename("a/b:c*d?"), "a_b_c_d_");
        assert_eq!(sanitize_filename("CON"), "CON_");
        assert_eq!(sanitize_filename("名前 "), "名前");
    }
}
