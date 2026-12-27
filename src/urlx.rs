//! URL変換まわり: 画像URLの原寸化と、チャンネル入力の正規化。
//!
//! 日本語等の非ASCIIハンドルは、YouTube側のURL（ownerUrls等）では
//! パーセントエンコード形（`%E3%82%86...`）で返ることがある。
//! 保存・表示はデコード済みの形にそろえ、URLを組み立てるときだけ
//! エンコードする（v1.3.2）。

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

/// パーセントエンコードをデコードする。
/// 不正な `%` シーケンス（`%ZZ`、末尾の `%` 等）や、デコード結果が
/// UTF-8にならない場合は、その部分を文字のまま残す（壊れない）。
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("0");
            out.push(u8::from_str_radix(hex, 16).unwrap_or(b'%'));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    match String::from_utf8(out) {
        Ok(decoded) => decoded,
        // UTF-8として不正なら元の文字列をそのまま返す
        Err(_) => s.to_string(),
    }
}

/// 表示名等のテキスト用デコード。
/// 非ASCII文字のパーセントエンコード（`%E3%82%86...`）が含まれるときだけ
/// デコードし、`100%` や `%41` のような通常の `%` 表記は変えない。
pub fn decode_display_text(s: &str) -> String {
    let bytes = s.as_bytes();
    let has_encoded_non_ascii = (0..bytes.len().saturating_sub(2)).any(|i| {
        bytes[i] == b'%'
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
            && u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("0"), 16)
                .map(|b| b >= 0x80)
                .unwrap_or(false)
    });
    if has_encoded_non_ascii {
        percent_decode(s)
    } else {
        s.to_string()
    }
}

/// URLパスセグメント用にパーセントエンコードする。
/// ASCIIのハンドルで使う文字（英数字と `-` `_` `.` `~`）はそのまま。
pub fn percent_encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// ユーザー名（@handle）を保存・表示用の形にそろえる。
/// パーセントエンコード形はデコードし、`@` を付ける。空は空のまま。
pub fn normalize_handle(handle: &str) -> String {
    let h = handle.trim();
    if h.is_empty() {
        return String::new();
    }
    let decoded = percent_decode(h.trim_start_matches('@'));
    if decoded.is_empty() {
        String::new()
    } else {
        format!("@{decoded}")
    }
}

/// チャンネル入力を保存用の正規形にする。
/// - `@handle` / `handle` / エンコード形 / ハンドルURL → `@デコード済みhandle`
/// - `UC...` / チャンネルURL → `UC...`
/// - `/c/名前` / `/user/名前` → デコード済み名前のURL（ハンドルとは別物のため）
///
/// 解釈できない入力はトリムだけしてそのまま返す。
pub fn canonical_channel_input(input: &str) -> String {
    let s = input.trim().trim_end_matches('/');
    if s.is_empty() {
        return String::new();
    }
    if let Some(path) = youtube_path(s) {
        let segs: Vec<String> = path
            .split('/')
            .filter(|x| !x.is_empty())
            .map(percent_decode)
            .collect();
        return match segs.as_slice() {
            [h, ..] if h.starts_with('@') && valid_handle(&h[1..]) => {
                format!("@{}", &h[1..])
            }
            [kind, id, ..] if kind == "channel" && valid_channel_id(id) => id.clone(),
            [kind, name, ..] if (kind == "c" || kind == "user") && valid_handle(name) => {
                format!("https://www.youtube.com/{kind}/{name}")
            }
            _ => s.to_string(),
        };
    }
    let decoded = percent_decode(s);
    if let Some(h) = decoded.strip_prefix('@') {
        if valid_handle(h) {
            return format!("@{h}");
        }
        return s.to_string();
    }
    if valid_channel_id(&decoded) {
        return decoded;
    }
    if valid_handle(&decoded) && !decoded.contains([' ', '/', '\\']) {
        return format!("@{decoded}");
    }
    s.to_string()
}

/// 登録チャンネルの重複判定キー。
/// エンコード形とデコード形、URL形と@形が同じキーになる。
/// チャンネルIDは大文字小文字を区別し、ハンドルは区別しない。
pub fn channel_input_key(input: &str) -> String {
    let canonical = canonical_channel_input(input);
    if valid_channel_id(&canonical) {
        format!("id:{canonical}")
    } else {
        format!("input:{}", canonical.to_lowercase())
    }
}

/// ユーザー名の重複判定キー（エンコード形とデコード形を同一視）。
pub fn handle_key(handle: &str) -> String {
    normalize_handle(handle).to_lowercase()
}

/// YouTube URLならパス部分を返す。URLでなければ None。
/// YouTube以外のホストのURLもパスを返し、呼び出し側で弾く材料にする
/// （`channel_posts_url` はホストを別途確認する）。
fn youtube_path(s: &str) -> Option<String> {
    if let Some(rest) = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
    {
        let (host, p) = match rest.split_once('/') {
            Some((h, p)) => (h, format!("/{p}")),
            None => (rest, "/".to_string()),
        };
        if !host.ends_with("youtube.com") {
            return None;
        }
        Some(p.split(['?', '#']).next().unwrap_or(&p).to_string())
    } else if s.starts_with("www.youtube.com/") || s.starts_with("youtube.com/") {
        let p = format!("/{}", s.split_once('/').unwrap().1);
        Some(p.split(['?', '#']).next().unwrap_or(&p).to_string())
    } else {
        None
    }
}

/// チャンネル入力を投稿タブURLへ正規化する。
///
/// 対応形式:
/// - `@handle`（日本語ハンドル、パーセントエンコード形も可）
/// - `UC...`（チャンネルID、24文字）
/// - `handle`（@なしの単語はハンドルとして扱う）
/// - `https://www.youtube.com/@handle` / `.../@handle/posts` / `.../@handle/community`
///   （日本語の生URL・エンコード済みURLのどちらも可）
/// - `https://www.youtube.com/channel/UC...`
/// - `https://www.youtube.com/c/name` / `.../user/name`
/// - スキームなしの `www.youtube.com/@handle`
///
/// 組み立てるURLの非ASCII部分はパーセントエンコードする。
pub fn channel_posts_url(input: &str) -> Result<String, String> {
    let s = input.trim().trim_end_matches('/');
    if s.is_empty() {
        return Err("チャンネルが空です".to_string());
    }

    // URL形式かどうか判定する（YouTube以外のURLはここで弾く）
    let is_url = s.starts_with("https://")
        || s.starts_with("http://")
        || s.starts_with("www.youtube.com/")
        || s.starts_with("youtube.com/");
    if is_url {
        let Some(path) = youtube_path(s) else {
            return Err(format!("YouTubeのURLではありません: {input}"));
        };
        let segs: Vec<String> = path
            .split('/')
            .filter(|x| !x.is_empty())
            .map(percent_decode)
            .collect();
        return match segs.as_slice() {
            [h, ..] if h.starts_with('@') && valid_handle(&h[1..]) => Ok(format!(
                "https://www.youtube.com/@{}/posts",
                percent_encode_segment(&h[1..])
            )),
            [kind, id, ..] if kind == "channel" && valid_channel_id(id) => {
                Ok(format!("https://www.youtube.com/channel/{id}/posts"))
            }
            [kind, name, ..]
                if (kind == "c" || kind == "user") && valid_handle(name) =>
            {
                Ok(format!(
                    "https://www.youtube.com/{kind}/{}/posts",
                    percent_encode_segment(name)
                ))
            }
            _ => Err(format!(
                "チャンネルURLとして解釈できません: {input}（@ハンドル / チャンネルURL / UC… のIDを指定してください）"
            )),
        };
    }

    let decoded = percent_decode(s);
    if let Some(h) = decoded.strip_prefix('@') {
        if valid_handle(h) {
            return Ok(format!(
                "https://www.youtube.com/@{}/posts",
                percent_encode_segment(h)
            ));
        }
        return Err(format!("ハンドルが不正です: {input}"));
    }
    if valid_channel_id(&decoded) {
        return Ok(format!("https://www.youtube.com/channel/{decoded}/posts"));
    }
    if valid_handle(&decoded) && !decoded.contains([' ', '/', '\\']) {
        return Ok(format!(
            "https://www.youtube.com/@{}/posts",
            percent_encode_segment(&decoded)
        ));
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
    fn japanese_handle_inputs() {
        // 日本語ハンドルの4形式（@付き／単体／生URL／エンコード済みURL）は
        // すべて同じエンコード済み投稿タブURLになる
        let encoded = "%E3%82%86%E3%82%8B%E8%A8%80%E8%AA%9E%E5%AD%A6%E3%83%A9%E3%82%B8%E3%82%AA";
        let expected = format!("https://www.youtube.com/@{encoded}/posts");
        assert_eq!(channel_posts_url("@ゆる言語学ラジオ").unwrap(), expected);
        assert_eq!(channel_posts_url("ゆる言語学ラジオ").unwrap(), expected);
        assert_eq!(
            channel_posts_url("https://www.youtube.com/@ゆる言語学ラジオ").unwrap(),
            expected
        );
        assert_eq!(
            channel_posts_url(&format!("https://www.youtube.com/@{encoded}/posts")).unwrap(),
            expected
        );
        // @付きエンコード形・単体エンコード形も可
        assert_eq!(channel_posts_url(&format!("@{encoded}")).unwrap(), expected);
        assert_eq!(channel_posts_url(encoded).unwrap(), expected);
        // /c/ の日本語名もエンコードして組み立てる
        assert_eq!(
            channel_posts_url("https://www.youtube.com/c/ゆる言語学ラジオ").unwrap(),
            format!("https://www.youtube.com/c/{encoded}/posts")
        );
    }

    #[test]
    fn ascii_handle_unchanged() {
        // ASCIIハンドルのURL・保存形は従来どおり
        assert_eq!(
            channel_posts_url("@Android").unwrap(),
            "https://www.youtube.com/@Android/posts"
        );
        assert_eq!(canonical_channel_input("@Android"), "@Android");
        assert_eq!(normalize_handle("@Android"), "@Android");
        assert_eq!(percent_encode_segment("a-b_c.d~e"), "a-b_c.d~e");
    }

    #[test]
    fn percent_decode_and_normalize() {
        let encoded = "@%E3%82%86%E3%82%8B%E8%A8%80%E8%AA%9E%E5%AD%A6%E3%83%A9%E3%82%B8%E3%82%AA";
        assert_eq!(normalize_handle(encoded), "@ゆる言語学ラジオ");
        assert_eq!(normalize_handle("ゆる言語学ラジオ"), "@ゆる言語学ラジオ");
        assert_eq!(normalize_handle(""), "");
        assert_eq!(percent_decode("%41%42"), "AB");
        // 不正な%は文字のまま残り、壊れない
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%ZZ"), "%ZZ");
        assert_eq!(percent_decode("%E3%82"), "%E3%82");
        assert!(channel_posts_url("@100%").is_err());
        assert!(channel_posts_url("@%ZZ").is_err());
        // 表示名用: 非ASCIIエンコードだけデコードし、通常の%は変えない
        assert_eq!(
            decode_display_text(
                "%E3%82%86%E3%82%8B%E8%A8%80%E8%AA%9E%E5%AD%A6%E3%83%A9%E3%82%B8%E3%82%AA"
            ),
            "ゆる言語学ラジオ"
        );
        assert_eq!(decode_display_text("達成率100%"), "達成率100%");
        assert_eq!(decode_display_text("%41チャンネル"), "%41チャンネル");
    }

    #[test]
    fn canonical_input_and_keys() {
        let encoded = "%E3%82%86%E3%82%8B%E8%A8%80%E8%AA%9E%E5%AD%A6%E3%83%A9%E3%82%B8%E3%82%AA";
        // 保存形はデコード済み@ハンドルにそろう
        assert_eq!(
            canonical_channel_input(&format!("https://www.youtube.com/@{encoded}")),
            "@ゆる言語学ラジオ"
        );
        assert_eq!(
            canonical_channel_input("https://www.youtube.com/@ゆる言語学ラジオ/posts"),
            "@ゆる言語学ラジオ"
        );
        assert_eq!(
            canonical_channel_input("https://www.youtube.com/channel/UCBR8-60-B28hp2BmDPdntcQ"),
            "UCBR8-60-B28hp2BmDPdntcQ"
        );
        // エンコード形とデコード形、URL形と@形は同じ重複判定キー
        assert_eq!(
            channel_input_key(&format!("@{encoded}")),
            channel_input_key("@ゆる言語学ラジオ")
        );
        assert_eq!(
            channel_input_key("https://www.youtube.com/@Android"),
            channel_input_key("@android")
        );
        assert_eq!(
            handle_key(&format!("@{encoded}")),
            handle_key("@ゆる言語学ラジオ")
        );
    }

    #[test]
    fn sanitize() {
        assert_eq!(sanitize_filename("a/b:c*d?"), "a_b_c_d_");
        assert_eq!(sanitize_filename("CON"), "CON_");
        assert_eq!(sanitize_filename("名前 "), "名前");
    }
}
