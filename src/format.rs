//! 保存形式の選択・判定・変換（v2）。
//!
//! - 静止画: オリジナル / JPG / PNG / JXL / WebP
//! - アニメーション（GIF・animated WebP・APNG等）: オリジナル / GIF / MP4 / MOV / WebM
//!
//! JPG / PNG / WebP（静止画）は純Rust（imageクレート）で変換する。
//! JXL と動画系（MP4/MOV/WebM）、アニメーション→GIF は ffmpeg を使う。
//! ffmpeg が見つからない・変換に失敗した場合は、呼び出し側がオリジナルを
//! 保存してログに警告を出す（黙って失敗しない）。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    #[default]
    Original,
    Jpg,
    Png,
    Jxl,
    Webp,
}

impl ImageFormat {
    pub const ALL: [ImageFormat; 5] = [
        ImageFormat::Original,
        ImageFormat::Jpg,
        ImageFormat::Png,
        ImageFormat::Jxl,
        ImageFormat::Webp,
    ];
    pub fn label(self) -> &'static str {
        match self {
            ImageFormat::Original => "オリジナル（変換なし）",
            ImageFormat::Jpg => "JPG",
            ImageFormat::Png => "PNG",
            ImageFormat::Jxl => "JXL（ffmpeg必要）",
            ImageFormat::Webp => "WebP",
        }
    }
    /// 変換先拡張子。Original は None。
    pub fn ext(self) -> Option<&'static str> {
        match self {
            ImageFormat::Original => None,
            ImageFormat::Jpg => Some("jpg"),
            ImageFormat::Png => Some("png"),
            ImageFormat::Jxl => Some("jxl"),
            ImageFormat::Webp => Some("webp"),
        }
    }
    pub fn parse(s: &str) -> Option<ImageFormat> {
        match s.trim().to_ascii_lowercase().as_str() {
            "original" | "orig" | "none" => Some(ImageFormat::Original),
            "jpg" | "jpeg" => Some(ImageFormat::Jpg),
            "png" => Some(ImageFormat::Png),
            "jxl" | "jpegxl" | "jpeg-xl" => Some(ImageFormat::Jxl),
            "webp" => Some(ImageFormat::Webp),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnimFormat {
    #[default]
    Original,
    Gif,
    Mp4,
    Mov,
    Webm,
}

impl AnimFormat {
    pub const ALL: [AnimFormat; 5] = [
        AnimFormat::Original,
        AnimFormat::Gif,
        AnimFormat::Mp4,
        AnimFormat::Mov,
        AnimFormat::Webm,
    ];
    pub fn label(self) -> &'static str {
        match self {
            AnimFormat::Original => "オリジナル（変換なし）",
            AnimFormat::Gif => "GIF（ffmpeg必要）",
            AnimFormat::Mp4 => "MP4（ffmpeg必要）",
            AnimFormat::Mov => "MOV（ffmpeg必要）",
            AnimFormat::Webm => "WebM（ffmpeg必要）",
        }
    }
    pub fn ext(self) -> Option<&'static str> {
        match self {
            AnimFormat::Original => None,
            AnimFormat::Gif => Some("gif"),
            AnimFormat::Mp4 => Some("mp4"),
            AnimFormat::Mov => Some("mov"),
            AnimFormat::Webm => Some("webm"),
        }
    }
    pub fn parse(s: &str) -> Option<AnimFormat> {
        match s.trim().to_ascii_lowercase().as_str() {
            "original" | "orig" | "none" => Some(AnimFormat::Original),
            "gif" => Some(AnimFormat::Gif),
            "mp4" => Some(AnimFormat::Mp4),
            "mov" => Some(AnimFormat::Mov),
            "webm" => Some(AnimFormat::Webm),
            _ => None,
        }
    }
}

pub const DEFAULT_QUALITY: u8 = 92;

fn default_quality() -> u8 {
    DEFAULT_QUALITY
}

/// 形式設定一式。state.json に保存され、ジョブ開始時にスナップショットされる。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormatSettings {
    #[serde(default)]
    pub image_format: ImageFormat,
    #[serde(default)]
    pub anim_format: AnimFormat,
    /// JPG / WebP / JXL / 動画の品質（1-100、大きいほど高品質）
    #[serde(default = "default_quality")]
    pub quality: u8,
    /// ffmpeg のパス（空 = exe隣 → PATH の順で自動検出）
    #[serde(default)]
    pub ffmpeg_path: String,
}

impl Default for FormatSettings {
    fn default() -> Self {
        Self {
            image_format: ImageFormat::Original,
            anim_format: AnimFormat::Original,
            quality: DEFAULT_QUALITY,
            ffmpeg_path: String::new(),
        }
    }
}

impl FormatSettings {
    pub fn normalized(mut self) -> Self {
        if self.quality == 0 {
            self.quality = DEFAULT_QUALITY;
        }
        self.quality = self.quality.clamp(1, 100);
        self
    }
    /// この設定で ffmpeg が必要になり得るか。
    pub fn needs_ffmpeg(&self) -> bool {
        self.image_format == ImageFormat::Jxl || self.anim_format != AnimFormat::Original
    }
    /// ダウンロード前に「保存され得る拡張子」の候補。
    /// 両方オリジナルなら None（拡張子不明＝従来通り何でも既存扱い）。
    pub fn candidate_exts(&self) -> Option<Vec<&'static str>> {
        let mut v = Vec::new();
        if let Some(e) = self.image_format.ext() {
            v.push(e);
        }
        if let Some(e) = self.anim_format.ext() {
            if !v.contains(&e) {
                v.push(e);
            }
        }
        // 片方がオリジナルだと、その種類の拡張子は不定なので候補を絞れない。
        // ただし変換指定がある側のファイルが既にあればスキップしてよい
        // （同一URLの内容は不変なので、既存の変換済みファイルは正しい種類）。
        if v.is_empty() {
            None
        } else {
            Some(v)
        }
    }
}

/// マジックバイトから拡張子を判定する。
pub fn detect_ext(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpg");
    }
    if head.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Some("png");
    }
    if head.starts_with(b"GIF8") {
        return Some("gif");
    }
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return Some("webp");
    }
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        // avif / heic / mp4 系
        let brand = &head[8..12];
        if brand.starts_with(b"avif") || brand.starts_with(b"avis") {
            return Some("avif");
        }
        if brand.starts_with(b"heic") || brand.starts_with(b"heix") || brand.starts_with(b"mif1") {
            return Some("heic");
        }
        return Some("mp4");
    }
    // JPEG XL: 裸の codestream (FF 0A) または ISOBMFF コンテナ
    if head.starts_with(&[0xFF, 0x0A]) {
        return Some("jxl");
    }
    if head.len() >= 12 && &head[4..8] == b"JXL " {
        return Some("jxl");
    }
    if head.len() >= 4 && &head[0..4] == b"\x1a\x45\xdf\xa3" {
        return Some("webm");
    }
    if head.starts_with(b"BM") {
        return Some("bmp");
    }
    None
}

/// バイト列がアニメーションかどうか判定する。
/// GIF（複数フレーム）/ animated WebP（ANIM・VP8Xフラグ）/ APNG（acTL）に対応。
pub fn is_animated(data: &[u8]) -> bool {
    if data.starts_with(b"GIF8") {
        return gif_frame_count(data) > 1;
    }
    if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return webp_is_animated(data);
    }
    if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        return png_is_apng(data);
    }
    false
}

/// GIFのブロック構造を辿って Image Descriptor の数を数える（2つ見つけたら打ち切り）。
fn gif_frame_count(data: &[u8]) -> usize {
    if data.len() < 13 {
        return 0;
    }
    let packed = data[10];
    let mut pos = 13usize;
    if packed & 0x80 != 0 {
        let gct_size = 3 * (1usize << ((packed & 0x07) + 1));
        pos += gct_size;
    }
    let mut frames = 0usize;
    while pos < data.len() {
        match data[pos] {
            0x2C => {
                // Image Descriptor
                frames += 1;
                if frames > 1 {
                    return frames;
                }
                if pos + 10 > data.len() {
                    break;
                }
                let ipacked = data[pos + 9];
                pos += 10;
                if ipacked & 0x80 != 0 {
                    pos += 3 * (1usize << ((ipacked & 0x07) + 1));
                }
                // LZW最小コードサイズ1バイト + サブブロック列
                pos += 1;
                pos = skip_sub_blocks(data, pos);
            }
            0x21 => {
                // Extension: ラベル1バイト + サブブロック列
                pos += 2;
                pos = skip_sub_blocks(data, pos);
            }
            0x3B => break, // Trailer
            _ => break,    // 不正な構造
        }
    }
    frames
}

fn skip_sub_blocks(data: &[u8], mut pos: usize) -> usize {
    while pos < data.len() {
        let size = data[pos] as usize;
        pos += 1;
        if size == 0 {
            break;
        }
        pos += size;
    }
    pos
}

fn webp_is_animated(data: &[u8]) -> bool {
    let mut pos = 12usize;
    while pos + 8 <= data.len() {
        let fourcc = &data[pos..pos + 4];
        let size = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]])
            as usize;
        if fourcc == b"ANIM" {
            return true;
        }
        if fourcc == b"VP8X" && pos + 8 < data.len() {
            // VP8Xフラグ: bit1 (0x02) = アニメーション
            if data[pos + 8] & 0x02 != 0 {
                return true;
            }
        }
        pos += 8 + size + (size % 2);
    }
    false
}

fn png_is_apng(data: &[u8]) -> bool {
    let mut pos = 8usize;
    while pos + 8 <= data.len() {
        let size =
            u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
        let ctype = &data[pos + 4..pos + 8];
        if ctype == b"acTL" {
            return true;
        }
        if ctype == b"IDAT" {
            return false; // acTLはIDATより前にあるはず
        }
        pos += 12 + size;
    }
    false
}

/// ffmpeg の場所を解決する。指定パス → exe隣 → PATH の順。
/// 見つからなければ None。
pub fn resolve_ffmpeg(configured: &str) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        if p.is_file() {
            return Some(p);
        }
        // フォルダ指定の場合は中の ffmpeg(.exe) を探す
        if p.is_dir() {
            for name in ["ffmpeg.exe", "ffmpeg"] {
                let cand = p.join(name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
        return None;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in ["ffmpeg.exe", "ffmpeg"] {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    // PATH 上の ffmpeg が実行できるか確認
    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-version");
    hide_window(&mut cmd);
    if let Ok(out) = cmd.output() {
        if out.status.success() {
            return Some(PathBuf::from("ffmpeg"));
        }
    }
    None
}

/// ffmpeg のバージョン文字列（検出表示用）。実行できなければ None。
pub fn ffmpeg_version(path: &Path) -> Option<String> {
    let mut cmd = Command::new(path);
    cmd.arg("-version");
    hide_window(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().next().map(|l| l.trim().to_string())
}

/// ffmpeg が libjxl エンコーダを持つか。
pub fn ffmpeg_has_libjxl(path: &Path) -> bool {
    let mut cmd = Command::new(path);
    cmd.args(["-hide_banner", "-encoders"]);
    hide_window(&mut cmd);
    match cmd.output() {
        Ok(out) => String::from_utf8_lossy(&out.stdout).contains("libjxl"),
        Err(_) => false,
    }
}

#[cfg(target_os = "windows")]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}
#[cfg(not(target_os = "windows"))]
fn hide_window(_cmd: &mut Command) {}

/// 変換結果。
pub enum ConvertOutcome {
    /// 変換済みファイル（入力とは別パス）
    Converted(PathBuf),
    /// 変換不要（オリジナル指定 or 既に希望形式）
    NotNeeded,
}

/// ダウンロード済み一時ファイルを希望形式へ変換する。
///
/// - `input`: ダウンロードしたバイト列のファイル
/// - `data_head`: 判定用に読み込んだ先頭部分ではなく全体（アニメ判定に必要）。
///   大きい場合に備え、呼び出し側は全体を渡す（コミュニティ画像は通常数MB以下）。
/// - 変換先は input と同じフォルダの `stem.conv.<ext>`。
/// - 失敗時は Err（呼び出し側はオリジナル保存にフォールバックする）。
pub fn convert(
    input: &Path,
    data: &[u8],
    settings: &FormatSettings,
) -> Result<ConvertOutcome, String> {
    let src_ext = detect_ext(data).unwrap_or("jpg");
    let animated = is_animated(data);
    let target_ext: Option<&'static str> = if animated {
        settings.anim_format.ext()
    } else {
        settings.image_format.ext()
    };
    let Some(target) = target_ext else {
        return Ok(ConvertOutcome::NotNeeded);
    };
    // 既に希望形式なら再エンコードしない（画質劣化・時間の無駄を避ける）。
    // jpg/jpeg は同一視する。
    if src_ext == target {
        return Ok(ConvertOutcome::NotNeeded);
    }

    let out_path = input.with_extension(format!("conv.{target}"));
    let _ = std::fs::remove_file(&out_path);

    let result = if animated {
        convert_animated(input, data, &out_path, target, settings)
    } else {
        match target {
            "jpg" | "png" | "webp" => convert_static_pure(input, data, &out_path, target, settings),
            // JXL は ffmpeg (libjxl) が必要
            _ => convert_with_ffmpeg(input, &out_path, target, settings, false),
        }
    };
    match result {
        Ok(()) => {
            if out_path.is_file() && std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0) > 0
            {
                Ok(ConvertOutcome::Converted(out_path))
            } else {
                Err(format!("変換結果が空でした（{target}）"))
            }
        }
        Err(e) => {
            let _ = std::fs::remove_file(&out_path);
            Err(e)
        }
    }
}

/// 静止画の純Rust変換（JPG/PNG/WebP）。
fn convert_static_pure(
    input: &Path,
    data: &[u8],
    out_path: &Path,
    target: &str,
    settings: &FormatSettings,
) -> Result<(), String> {
    let img = image::load_from_memory(data).map_err(|e| format!("画像デコード失敗: {e}"))?;
    match target {
        "jpg" => {
            // 透過は白背景に合成
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let mut rgb = image::RgbImage::new(w, h);
            for (dst, src) in rgb.pixels_mut().zip(rgba.pixels()) {
                let a = src[3] as u32;
                for c in 0..3 {
                    dst[c] = ((src[c] as u32 * a + 255 * (255 - a)) / 255) as u8;
                }
            }
            let mut buf = std::io::Cursor::new(Vec::new());
            let encoder =
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, settings.quality);
            rgb.write_with_encoder(encoder)
                .map_err(|e| format!("JPGエンコード失敗: {e}"))?;
            std::fs::write(out_path, buf.into_inner()).map_err(|e| format!("書き込み失敗: {e}"))?;
            Ok(())
        }
        "png" => img
            .save_with_format(out_path, image::ImageFormat::Png)
            .map_err(|e| format!("PNGエンコード失敗: {e}")),
        "webp" => {
            // imageクレートのWebPエンコーダはロスレス。品質指定は効かないが劣化なし。
            // ffmpegがある場合は品質指定付きでそちらを使う。
            if let Some(ffmpeg) = resolve_ffmpeg(&settings.ffmpeg_path) {
                if run_ffmpeg(
                    &ffmpeg,
                    &webp_args(out_path, settings),
                    Some(input),
                    out_path,
                )
                .is_ok()
                {
                    return Ok(());
                }
                // ffmpegで失敗したら純Rust（ロスレス）にフォールバック
                let _ = std::fs::remove_file(out_path);
            }
            img.save_with_format(out_path, image::ImageFormat::WebP)
                .map_err(|e| format!("WebPエンコード失敗: {e}"))
        }
        _ => Err(format!("純Rust変換に未対応の形式: {target}")),
    }
}

fn webp_args(out_path: &Path, settings: &FormatSettings) -> Vec<String> {
    // 入力は stdin 経由ではなくファイル指定にするため、呼び出し側で差し込む。
    // ここでは出力側の引数だけを返す（run_ffmpeg の input 仕様参照）。
    let _ = out_path;
    vec![
        "-c:v".into(),
        "libwebp".into(),
        "-quality".into(),
        settings.quality.to_string(),
        "-frames:v".into(),
        "1".into(),
    ]
}

/// アニメーション変換（GIF/MP4/MOV/WebM）。
/// 基本は ffmpeg。ただし ffmpeg は animated WebP のフレームを
/// デコードできないことがあるため、失敗時は純Rustでフレーム分解して
/// GIFは直接生成、動画はffmpegへPNG列をパイプする。
fn convert_animated(
    input: &Path,
    data: &[u8],
    out_path: &Path,
    target: &str,
    settings: &FormatSettings,
) -> Result<(), String> {
    match convert_with_ffmpeg(input, out_path, target, settings, true) {
        Ok(()) => Ok(()),
        Err(ffmpeg_err) => {
            let _ = std::fs::remove_file(out_path);
            convert_animated_via_frames(data, out_path, target, settings)
                .map_err(|frame_err| format!("{ffmpeg_err} / フレーム分解でも失敗: {frame_err}"))
        }
    }
}

/// 純Rustでアニメーションフレームを取り出す（GIF / animated WebP / APNG）。
fn decode_frames(data: &[u8]) -> Result<Vec<(image::RgbaImage, u32)>, String> {
    use image::AnimationDecoder;
    const MAX_FRAMES: usize = 3000;
    let cursor = std::io::Cursor::new(data.to_vec());
    let frames: Vec<image::ImageResult<image::Frame>> = if data.starts_with(b"GIF8") {
        let decoder = image::codecs::gif::GifDecoder::new(cursor)
            .map_err(|e| format!("GIFデコード失敗: {e}"))?;
        decoder.into_frames().collect()
    } else if data.len() >= 12 && &data[8..12] == b"WEBP" {
        let decoder = image::codecs::webp::WebPDecoder::new(cursor)
            .map_err(|e| format!("WebPデコード失敗: {e}"))?;
        decoder.into_frames().collect()
    } else if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        let decoder = image::codecs::png::PngDecoder::new(cursor)
            .map_err(|e| format!("PNGデコード失敗: {e}"))?
            .apng()
            .map_err(|e| format!("APNGデコード失敗: {e}"))?;
        decoder.into_frames().collect()
    } else {
        return Err("フレーム分解に未対応の形式です".to_string());
    };
    if frames.len() > MAX_FRAMES {
        return Err(format!("フレーム数が多すぎます（{}）", frames.len()));
    }
    let mut out = Vec::with_capacity(frames.len());
    for frame in frames {
        let frame = frame.map_err(|e| format!("フレームデコード失敗: {e}"))?;
        let (num, den) = frame.delay().numer_denom_ms();
        let delay_ms = num.checked_div(den).unwrap_or(100);
        out.push((frame.into_buffer(), delay_ms));
    }
    if out.len() < 2 {
        return Err("アニメーションフレームが1枚しかありません".to_string());
    }
    Ok(out)
}

fn convert_animated_via_frames(
    data: &[u8],
    out_path: &Path,
    target: &str,
    settings: &FormatSettings,
) -> Result<(), String> {
    let frames = decode_frames(data)?;
    if target == "gif" {
        let file = std::fs::File::create(out_path).map_err(|e| format!("書き込み失敗: {e}"))?;
        let mut encoder = image::codecs::gif::GifEncoder::new(std::io::BufWriter::new(file));
        encoder
            .set_repeat(image::codecs::gif::Repeat::Infinite)
            .map_err(|e| format!("GIFエンコード失敗: {e}"))?;
        for (img, delay_ms) in frames {
            let delay = image::Delay::from_numer_denom_ms(delay_ms.max(20), 1);
            let frame = image::Frame::from_parts(img, 0, 0, delay);
            encoder
                .encode_frame(frame)
                .map_err(|e| format!("GIFエンコード失敗: {e}"))?;
        }
        return Ok(());
    }
    // 動画: PNG列を ffmpeg の image2pipe へ流す。フレームレートは平均遅延から算出
    let ffmpeg = resolve_ffmpeg(&settings.ffmpeg_path)
        .ok_or_else(|| "ffmpegが見つかりません".to_string())?;
    let total_ms: u64 = frames.iter().map(|(_, d)| (*d).max(20) as u64).sum();
    let fps = (frames.len() as f64 * 1000.0 / total_ms.max(1) as f64).clamp(1.0, 60.0);
    let mut cmd = Command::new(&ffmpeg);
    cmd.arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-y")
        .args(["-f", "image2pipe", "-framerate", &format!("{fps:.3}")])
        .args(["-i", "pipe:0"])
        .args(ffmpeg_output_args(target, settings, true))
        .arg(out_path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    hide_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("ffmpeg実行失敗: {e}"))?;
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().expect("stdin piped");
        for (img, _) in &frames {
            let mut buf = std::io::Cursor::new(Vec::new());
            img.write_to(&mut buf, image::ImageFormat::Png)
                .map_err(|e| format!("フレームPNG化失敗: {e}"))?;
            stdin
                .write_all(buf.get_ref())
                .map_err(|e| format!("ffmpegへの書き込み失敗: {e}"))?;
        }
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("ffmpeg実行失敗: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "ffmpeg変換失敗: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn convert_with_ffmpeg(
    input: &Path,
    out_path: &Path,
    target: &str,
    settings: &FormatSettings,
    animated: bool,
) -> Result<(), String> {
    let ffmpeg = resolve_ffmpeg(&settings.ffmpeg_path).ok_or_else(|| {
        format!(
            "ffmpegが見つからないため{target}へ変換できません（設定でffmpegのパスを指定するか、PATHにffmpegを追加してください）"
        )
    })?;
    if target == "jxl" && !ffmpeg_has_libjxl(&ffmpeg) {
        return Err(
            "ffmpegにlibjxlエンコーダが無いためJXLへ変換できません（libjxl有効なffmpegが必要です）"
                .to_string(),
        );
    }
    let args = ffmpeg_output_args(target, settings, animated);
    run_ffmpeg(&ffmpeg, &args, Some(input), out_path)
}

/// ffmpeg の出力側引数を組み立てる（単体テスト対象）。
pub fn ffmpeg_output_args(target: &str, settings: &FormatSettings, animated: bool) -> Vec<String> {
    let q = settings.quality.clamp(1, 100) as i32;
    let mut args: Vec<String> = vec!["-map_metadata".into(), "-1".into(), "-an".into()];
    match target {
        "jxl" => {
            // libjxl: distance 0=ロスレス, 1.0≒高品質。品質100→0, 92→0.8, 50→5
            let distance = ((100 - q) as f32 / 10.0).clamp(0.0, 15.0);
            args.extend([
                "-c:v".into(),
                "libjxl".into(),
                "-distance".into(),
                format!("{distance:.2}"),
                "-effort".into(),
                "7".into(),
                "-frames:v".into(),
                "1".into(),
            ]);
        }
        "gif" => {
            // パレット生成→適用で画質を確保
            args.extend([
                "-filter_complex".into(),
                "[0:v]split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5".into(),
                "-loop".into(),
                "0".into(),
            ]);
        }
        "mp4" | "mov" => {
            // H.264。奇数寸法は偶数に切り下げ（yuv420pの制約）
            let crf = (51 - (q * 51 / 100)).clamp(0, 51);
            args.extend([
                "-vf".into(),
                "scale=trunc(iw/2)*2:trunc(ih/2)*2".into(),
                "-c:v".into(),
                "libx264".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-crf".into(),
                crf.to_string(),
                "-preset".into(),
                "medium".into(),
            ]);
            if target == "mp4" {
                args.extend(["-movflags".into(), "+faststart".into()]);
            }
        }
        "webm" => {
            let crf = (63 - (q * 63 / 100)).clamp(0, 63);
            args.extend([
                "-vf".into(),
                "scale=trunc(iw/2)*2:trunc(ih/2)*2".into(),
                "-c:v".into(),
                "libvpx-vp9".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-crf".into(),
                crf.to_string(),
                "-b:v".into(),
                "0".into(),
                "-row-mt".into(),
                "1".into(),
            ]);
        }
        "webp" => {
            args.extend(webp_args(Path::new(""), settings));
        }
        _ => {}
    }
    let _ = animated;
    args
}

/// ffmpeg を実行する。
fn run_ffmpeg(
    ffmpeg: &Path,
    output_args: &[String],
    input: Option<&Path>,
    out_path: &Path,
) -> Result<(), String> {
    let input = input.ok_or_else(|| "ffmpeg入力が指定されていません".to_string())?;
    let mut cmd = Command::new(ffmpeg);
    cmd.arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-y")
        .arg("-i")
        .arg(input)
        .args(output_args)
        .arg(out_path);
    hide_window(&mut cmd);
    let out = cmd.output().map_err(|e| format!("ffmpeg実行失敗: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail: String = stderr
            .lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" / ");
        Err(format!("ffmpeg変換失敗: {tail}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_png_bytes(animated: bool) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        let mut bytes = buf.into_inner();
        if animated {
            // IHDRの直後（33バイト目）に acTL チャンクを差し込む
            let mut chunk = Vec::new();
            chunk.extend_from_slice(&8u32.to_be_bytes());
            chunk.extend_from_slice(b"acTL");
            chunk.extend_from_slice(&2u32.to_be_bytes()); // num_frames
            chunk.extend_from_slice(&0u32.to_be_bytes()); // num_plays
            chunk.extend_from_slice(&[0, 0, 0, 0]); // CRC（判定では見ない）
            bytes.splice(33..33, chunk);
        }
        bytes
    }

    fn make_gif_bytes(frames: usize) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut buf);
            for i in 0..frames {
                let img =
                    image::RgbaImage::from_pixel(8, 8, image::Rgba([(i * 40) as u8, 0, 0, 255]));
                let frame =
                    image::Frame::from_parts(img, 0, 0, image::Delay::from_numer_denom_ms(100, 1));
                enc.encode_frame(frame).unwrap();
            }
        }
        buf
    }

    #[test]
    fn animated_detection() {
        assert!(!is_animated(&make_png_bytes(false)));
        assert!(is_animated(&make_png_bytes(true)));
        assert!(!is_animated(&make_gif_bytes(1)));
        assert!(is_animated(&make_gif_bytes(3)));
        // animated WebP: RIFF/WEBP + VP8X(アニメーションフラグ) + ANIM
        let mut webp = Vec::new();
        webp.extend_from_slice(b"RIFF");
        webp.extend_from_slice(&40u32.to_le_bytes());
        webp.extend_from_slice(b"WEBP");
        webp.extend_from_slice(b"VP8X");
        webp.extend_from_slice(&10u32.to_le_bytes());
        webp.push(0x02); // animation flag
        webp.extend_from_slice(&[0; 9]);
        assert!(is_animated(&webp));
        // 静止WebP（VP8L）
        let mut still = Vec::new();
        still.extend_from_slice(b"RIFF");
        still.extend_from_slice(&20u32.to_le_bytes());
        still.extend_from_slice(b"WEBP");
        still.extend_from_slice(b"VP8L");
        still.extend_from_slice(&5u32.to_le_bytes());
        still.extend_from_slice(&[0; 5]);
        assert!(!is_animated(&still));
    }

    #[test]
    fn format_parse_and_ext() {
        assert_eq!(ImageFormat::parse("JPG"), Some(ImageFormat::Jpg));
        assert_eq!(ImageFormat::parse("jpeg"), Some(ImageFormat::Jpg));
        assert_eq!(ImageFormat::parse("jxl"), Some(ImageFormat::Jxl));
        assert_eq!(ImageFormat::parse("original"), Some(ImageFormat::Original));
        assert_eq!(ImageFormat::parse("bmp"), None);
        assert_eq!(AnimFormat::parse("mp4"), Some(AnimFormat::Mp4));
        assert_eq!(AnimFormat::parse("webm"), Some(AnimFormat::Webm));
        assert_eq!(AnimFormat::parse("png"), None);
        assert_eq!(detect_ext(&[0xFF, 0x0A, 0x00]), Some("jxl"));
        assert_eq!(detect_ext(b"\x00\x00\x00\x0cJXL \r\n\x87\n"), Some("jxl"));
        assert_eq!(detect_ext(b"\x1a\x45\xdf\xa3xxxx"), Some("webm"));
    }

    #[test]
    fn ffmpeg_args() {
        let s = FormatSettings {
            quality: 92,
            ..Default::default()
        };
        let mp4 = ffmpeg_output_args("mp4", &s, true).join(" ");
        assert!(mp4.contains("libx264") && mp4.contains("yuv420p") && mp4.contains("faststart"));
        let webm = ffmpeg_output_args("webm", &s, true).join(" ");
        assert!(webm.contains("libvpx-vp9"));
        let gif = ffmpeg_output_args("gif", &s, true).join(" ");
        assert!(gif.contains("palettegen"));
        let jxl = ffmpeg_output_args("jxl", &s, false).join(" ");
        assert!(jxl.contains("libjxl"));
    }

    #[test]
    fn static_pure_conversions() {
        let dir = std::env::temp_dir().join(format!("ycd-fmt-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = make_png_bytes(false);
        let input = dir.join("a.part");
        std::fs::write(&input, &png).unwrap();
        for (fmt, ext) in [
            (ImageFormat::Jpg, "jpg"),
            (ImageFormat::Png, "png"),
            (ImageFormat::Webp, "webp"),
        ] {
            // PNG→PNGは変換不要になるので、入力はPNGのままJPG/WebPを確認し、
            // PNGはJPG入力から確認する
            let (data, in_path) = if fmt == ImageFormat::Png {
                let jpg_settings = FormatSettings {
                    image_format: ImageFormat::Jpg,
                    ..Default::default()
                };
                match convert(&input, &png, &jpg_settings).unwrap() {
                    ConvertOutcome::Converted(p) => {
                        let d = std::fs::read(&p).unwrap();
                        (d, p)
                    }
                    ConvertOutcome::NotNeeded => panic!("jpg conversion expected"),
                }
            } else {
                (png.clone(), input.clone())
            };
            let settings = FormatSettings {
                image_format: fmt,
                // WebPは純Rust経路（ロスレス）も検証するためffmpegを無効化
                ffmpeg_path: "/nonexistent/ffmpeg".to_string(),
                ..Default::default()
            };
            match convert(&in_path, &data, &settings).unwrap() {
                ConvertOutcome::Converted(p) => {
                    let out = std::fs::read(&p).unwrap();
                    assert_eq!(detect_ext(&out), Some(ext), "{ext} magic");
                }
                ConvertOutcome::NotNeeded => panic!("{ext} conversion expected"),
            }
        }
        // オリジナル指定は変換なし
        let settings = FormatSettings::default();
        assert!(matches!(
            convert(&input, &png, &settings).unwrap(),
            ConvertOutcome::NotNeeded
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn animated_and_jxl_conversions_with_ffmpeg() {
        // ffmpegが無い環境ではスキップ
        let Some(ffmpeg) = resolve_ffmpeg("") else {
            eprintln!("ffmpeg not found; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("ycd-fmt-anim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        // アニメーションGIF → mp4 / mov / webm
        let gif = make_gif_bytes(5);
        let input = dir.join("anim.part");
        std::fs::write(&input, &gif).unwrap();
        for (fmt, ext) in [
            (AnimFormat::Mp4, "mp4"),
            (AnimFormat::Mov, "mov"),
            (AnimFormat::Webm, "webm"),
        ] {
            let settings = FormatSettings {
                anim_format: fmt,
                ..Default::default()
            };
            match convert(&input, &gif, &settings).unwrap() {
                ConvertOutcome::Converted(p) => {
                    let out = std::fs::read(&p).unwrap();
                    assert!(!out.is_empty());
                    if ext == "webm" {
                        assert_eq!(detect_ext(&out), Some("webm"));
                    } else {
                        assert_eq!(&out[4..8], b"ftyp", "{ext} ftyp");
                    }
                }
                ConvertOutcome::NotNeeded => panic!("{ext} conversion expected"),
            }
        }
        // GIF→GIFは変換不要
        let settings = FormatSettings {
            anim_format: AnimFormat::Gif,
            ..Default::default()
        };
        assert!(matches!(
            convert(&input, &gif, &settings).unwrap(),
            ConvertOutcome::NotNeeded
        ));

        // 静止画PNG → JXL（libjxlがある場合のみ）
        if ffmpeg_has_libjxl(&ffmpeg) {
            let png = make_png_bytes(false);
            let pinput = dir.join("still.part");
            std::fs::write(&pinput, &png).unwrap();
            let settings = FormatSettings {
                image_format: ImageFormat::Jxl,
                ..Default::default()
            };
            match convert(&pinput, &png, &settings).unwrap() {
                ConvertOutcome::Converted(p) => {
                    let out = std::fs::read(&p).unwrap();
                    assert_eq!(detect_ext(&out), Some("jxl"));
                }
                ConvertOutcome::NotNeeded => panic!("jxl conversion expected"),
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn animated_webp_via_frames() {
        // ffmpegで合成した animated WebP を変換できるか。
        // ffmpegはanimated WebPを直接デコードできないため、
        // フレーム分解フォールバック経路の検証になる。
        let Some(ffmpeg) = resolve_ffmpeg("") else {
            eprintln!("ffmpeg not found; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("ycd-fmt-webp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let webp_path = dir.join("anim.webp");
        let status = Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=64x48:rate=10:duration=1",
                "-c:v",
                "libwebp_anim",
                "-loop",
                "0",
            ])
            .arg(&webp_path)
            .status();
        if !matches!(status, Ok(st) if st.success()) {
            eprintln!("libwebp_anim unavailable; skipping");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let webp = std::fs::read(&webp_path).unwrap();
        assert!(is_animated(&webp), "synthetic webp should be animated");
        let input = dir.join("anim.part");
        std::fs::write(&input, &webp).unwrap();
        for (fmt, ext) in [(AnimFormat::Mp4, "mp4"), (AnimFormat::Gif, "gif")] {
            let settings = FormatSettings {
                anim_format: fmt,
                ..Default::default()
            };
            match convert(&input, &webp, &settings).unwrap() {
                ConvertOutcome::Converted(p) => {
                    let out = std::fs::read(&p).unwrap();
                    assert!(!out.is_empty(), "{ext} empty");
                    if ext == "gif" {
                        assert!(is_animated(&out), "gif should stay animated");
                    } else {
                        assert_eq!(&out[4..8], b"ftyp");
                    }
                }
                ConvertOutcome::NotNeeded => panic!("{ext} conversion expected"),
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
