//! ジョブ実行: チャンネルごとに「ページ列挙 → 画像ダウンロード → 状態保存」を
//! 繰り返す。状態は毎回ディスクへ保存されるため、PC再起動後も続きから再開できる。
//!
//! 重複排除は3段構え:
//! 1. 画像URL（=s0化済み）インデックス（投稿・チャンネルをまたいでも有効）
//! 2. 保存先の既存ファイル（再実行時の差分取得）
//! 3. ファイル内容のSHA-256（URLが違っても同一画像なら二重保存しない）

use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use crate::format::{
    convert, detect_ext, ffmpeg_has_libjxl, resolve_ffmpeg, ConvertOutcome, FormatSettings,
};
use crate::meta::{approx_published_date, merge_and_write, PostRecord};
use crate::state::{
    load_state, normalize_parallel_downloads, save_state, CurrentChannel, JobProgress,
    PendingImage, PersistedState, RegisteredChannel,
};
use crate::urlx::{channel_input_key, handle_key, image_id_slug, sanitize_filename};
use crate::youtube::{build_client, ChannelInfo, ChannelSession, Page, PostImage};
use crate::{Event, JobConfig, Stats};

const MAX_PAGES: usize = 10_000;

/// 入力チャンネルを登録チャンネルへ追加する（既にあれば何もしない）。
/// ユーザー名を入れてダウンロードを押したら登録される（v1.3.0）。
fn ensure_registered(state: &mut PersistedState, inputs: &[String]) {
    for input in inputs {
        let input = input.trim();
        if input.is_empty() {
            continue;
        }
        // エンコード形とデコード形、URL形と@形を同一視して二重登録を防ぐ
        if !state
            .settings
            .channels
            .iter()
            .any(|c| channel_input_key(&c.input) == channel_input_key(input))
        {
            state
                .settings
                .channels
                .push(RegisteredChannel::new(input.to_string()));
        }
    }
}

/// 取得したプロフィールを登録チャンネルへ反映する（無ければ追加）。
/// 入力文字列・チャンネルID・ユーザー名のいずれかが一致するものを探す。
fn update_registered_profile(state: &mut PersistedState, profile: &crate::ChannelProfile) {
    let pos = state.settings.channels.iter().position(|c| {
        channel_input_key(&c.input) == channel_input_key(&profile.input)
            || (!profile.channel_id.is_empty() && c.channel_id == profile.channel_id)
            || (!profile.handle.is_empty() && handle_key(&c.handle) == handle_key(&profile.handle))
    });
    match pos {
        Some(i) => state.settings.channels[i].apply_profile(profile),
        None => {
            let mut channel = RegisteredChannel::new(profile.input.clone());
            channel.apply_profile(profile);
            state.settings.channels.push(channel);
        }
    }
}

/// 新規ジョブを開始する（既存の未完了ジョブは置き換える）。
pub fn run_job(config: &JobConfig, cancel: &AtomicBool, emit: &dyn Fn(Event)) {
    let loaded = crate::state::load_state_with_report();
    if let Some(notice) = &loaded.notice {
        emit(Event::Log(notice.clone()));
    }
    let mut state = loaded.state;
    ensure_registered(&mut state, &config.channels);
    state.settings.parallel_downloads = normalize_parallel_downloads(config.parallel_downloads);
    state.job = Some(JobProgress {
        queue: config.channels.clone(),
        current: None,
        max_posts: config.max_posts,
        output_dir: config.output_dir.to_string_lossy().to_string(),
        formats: config.formats.clone().normalized(),
        parallel_downloads: normalize_parallel_downloads(config.parallel_downloads),
    });
    if let Err(e) = save_state(&state) {
        emit(Event::Log(format!("状態保存に失敗: {e}")));
    }
    run_job_inner(state, config.cookie.as_deref(), cancel, emit);
}

/// 保存された未完了ジョブを再開する。ジョブが無ければ false。
/// parallel_override があれば並列数だけ差し替える（CLI --parallel 用）。
pub fn resume_job(
    cookie: Option<&str>,
    parallel_override: Option<usize>,
    cancel: &AtomicBool,
    emit: &dyn Fn(Event),
) -> bool {
    let loaded = crate::state::load_state_with_report();
    if let Some(notice) = &loaded.notice {
        emit(Event::Log(notice.clone()));
    }
    let mut state = loaded.state;
    if state.job.is_none() {
        return false;
    }
    if let Some(parallel) = parallel_override {
        if let Some(job) = state.job.as_mut() {
            job.parallel_downloads = normalize_parallel_downloads(parallel);
        }
        state.settings.parallel_downloads = normalize_parallel_downloads(parallel);
        let _ = save_state(&state);
    }
    emit(Event::Log("未完了ジョブを再開します".to_string()));
    run_job_inner(state, cookie, cancel, emit);
    true
}

/// 未完了ジョブの情報（GUIの再開ボタン表示用）。
/// (途中だったチャンネル名（開始前なら空）, 残りチャンネル数)
pub fn unfinished_job_info() -> Option<(String, usize)> {
    let state = load_state();
    let job = state.job?;
    let current = job
        .current
        .as_ref()
        .map(|c| c.channel_name.clone())
        .unwrap_or_default();
    Some((current, job.queue.len()))
}

struct Totals {
    downloaded: usize,
    skipped: usize,
    failed: usize,
    errors: Vec<String>,
}

fn run_job_inner(
    mut state: PersistedState,
    cookie: Option<&str>,
    cancel: &AtomicBool,
    emit: &dyn Fn(Event),
) {
    let client = match build_client() {
        Ok(c) => c,
        Err(e) => {
            emit(Event::Finished {
                ok: false,
                message: e,
            });
            return;
        }
    };
    let Some(job) = state.job.clone() else {
        emit(Event::Finished {
            ok: true,
            message: "実行するジョブがありません".to_string(),
        });
        return;
    };
    // 相対指定（初期値 "downloads" 等）はexeフォルダ基準で解決する。
    // 状態ファイルには相対指定のまま保存されるため、PC固有パスに依存しない。
    let output_dir = crate::resolve_output_dir(Path::new(&job.output_dir));
    {
        let f = &job.formats;
        emit(Event::Log(format!(
            "保存形式: 静止画={} / アニメーション={} / 品質={}",
            f.image_format.label(),
            f.anim_format.label(),
            f.quality
        )));
        emit(Event::Log(format!(
            "並列ダウンロード: 最大{}件同時（投稿の列挙は直列のまま）",
            normalize_parallel_downloads(job.parallel_downloads)
        )));
        if f.needs_ffmpeg() {
            match resolve_ffmpeg(&f.ffmpeg_path) {
                Some(path) => {
                    emit(Event::Log(format!("ffmpeg: {}", path.display())));
                    if f.image_format == crate::format::ImageFormat::Jxl
                        && !ffmpeg_has_libjxl(&path)
                    {
                        emit(Event::Log(
                            "警告: ffmpegにlibjxlが無いため、JXL変換はオリジナル保存にフォールバックします"
                                .to_string(),
                        ));
                    }
                }
                None => emit(Event::Log(
                    "警告: ffmpegが見つかりません。JXL/動画形式への変換はオリジナル保存にフォールバックします（設定でffmpegのパスを指定できます）"
                        .to_string(),
                )),
            }
        }
    }
    if let Err(e) = std::fs::create_dir_all(&output_dir) {
        emit(Event::Finished {
            ok: false,
            message: format!("保存先フォルダを作成できません: {e}"),
        });
        return;
    }

    let mut totals = Totals {
        downloaded: 0,
        skipped: 0,
        failed: 0,
        errors: Vec::new(),
    };
    let total_channels = job.queue.len() + usize::from(job.current.is_some());
    let mut channel_index = 0usize;

    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(job) = state.job.clone() else { break };
        if job.current.is_none() && job.queue.is_empty() {
            break;
        }
        channel_index += 1;
        emit(Event::Log(format!(
            "=== チャンネル {channel_index}/{total_channels} ==="
        )));
        match process_channel(
            &client,
            &mut state,
            &output_dir,
            cookie,
            cancel,
            emit,
            &mut totals,
        ) {
            Ok(()) => {}
            Err(ChannelError::Fatal(msg)) => {
                // 位置を保存したまま中断（再開可能）
                emit(Event::Log(format!("中断: {msg}（再開できます）")));
                totals.errors.push(msg);
                break;
            }
            Err(ChannelError::SkipChannel(msg)) => {
                emit(Event::Log(format!("エラー: {msg}")));
                totals.errors.push(msg);
                if let Some(job) = state.job.as_mut() {
                    job.current = None;
                }
                let _ = save_state(&state);
            }
        }
    }

    let cancelled = cancel.load(Ordering::Relaxed);
    let finished_all = state
        .job
        .as_ref()
        .map(|j| j.current.is_none() && j.queue.is_empty())
        .unwrap_or(true);
    if finished_all && !cancelled {
        state.job = None;
    }
    let _ = save_state(&state);

    let message = format!(
        "{}: ダウンロード {}枚 / スキップ（重複・既存） {}枚 / 失敗 {}枚{}{}",
        if cancelled {
            "中断（再開できます）"
        } else if finished_all {
            "完了"
        } else {
            "中断（再開できます）"
        },
        totals.downloaded,
        totals.skipped,
        totals.failed,
        if totals.errors.is_empty() {
            String::new()
        } else {
            format!(" / エラー {}件", totals.errors.len())
        },
        if finished_all || cancelled {
            ""
        } else {
            " / 未完了分は保存済み"
        }
    );
    emit(Event::Finished {
        ok: totals.errors.is_empty() && finished_all && !cancelled,
        message,
    });
}

enum ChannelError {
    /// このチャンネルを諦めて次へ
    SkipChannel(String),
    /// 位置を保って全体を中断（再開可能）
    Fatal(String),
}

/// 1チャンネル分を最後まで処理する。current が無ければ queue から取り出す。
#[allow(clippy::too_many_arguments)]
fn process_channel(
    client: &reqwest::blocking::Client,
    state: &mut PersistedState,
    output_dir: &Path,
    cookie: Option<&str>,
    cancel: &AtomicBool,
    emit: &dyn Fn(Event),
    totals: &mut Totals,
) -> Result<(), ChannelError> {
    let max_posts = state.job.as_ref().expect("job exists").max_posts;

    // セッション用意（新規開始 or 再開）
    let mut session: Option<ChannelSession> = None;
    let mut resumed_token = false;
    if state.job.as_ref().unwrap().current.is_none() {
        let input = state.job.as_mut().unwrap().queue.remove(0);
        emit(Event::Log(format!("チャンネル開始: {input}")));
        let mut sess = ChannelSession::open(client, &input, cookie, emit)
            .map_err(ChannelError::SkipChannel)?;
        emit(Event::Log(format!(
            "チャンネル: {} ({})",
            sess.info.name, sess.info.id
        )));
        // 登録チャンネルへプロフィール（ユーザー名・表示名・ID・
        // アイコン・ヘッダー）を保存し、GUIのブロック表示へも通知する
        let profile = sess.info.profile(&input);
        update_registered_profile(state, &profile);
        emit(Event::ChannelProfile(profile));
        let folder_name = channel_folder_name(&sess.info);
        let mut current = CurrentChannel {
            input: input.clone(),
            channel_name: sess.info.name.clone(),
            channel_id: sess.info.id.clone(),
            folder_name,
            next_token: None,
            enumeration_done: false,
            pages: 0,
            posts_seen: 0,
            processed_post_ids: Vec::new(),
            pending_images: Vec::new(),
            images_found: 0,
            downloaded: 0,
            skipped: 0,
            failed: 0,
            records_buffer: Vec::new(),
        };
        if let Some(page) = sess.take_first_page() {
            apply_page(&mut current, page, max_posts);
        }
        state.job.as_mut().unwrap().current = Some(current);
        session = Some(sess);
        save_state(state).map_err(ChannelError::Fatal)?;
    } else if let Some(current) = state.job.as_ref().unwrap().current.as_ref() {
        emit(Event::Log(format!(
            "チャンネル再開: {}（{}ページ目まで処理済み / 投稿{}件 / 未DL画像{}枚）",
            current.channel_name,
            current.pages,
            current.posts_seen,
            current.pending_images.len()
        )));
        resumed_token = !current.enumeration_done && current.next_token.is_some();
        // プロフィール未取得の登録チャンネルは、再開時に補完する（失敗しても続行）
        let input = current.input.clone();
        let missing = state
            .settings
            .channels
            .iter()
            .find(|c| channel_input_key(&c.input) == channel_input_key(&input))
            .map(|c| !c.has_profile())
            .unwrap_or(true);
        if missing {
            if let Ok(profile) = crate::youtube::fetch_channel_profile(&input, cookie) {
                update_registered_profile(state, &profile);
                emit(Event::ChannelProfile(profile));
                let _ = save_state(state);
            }
        }
    }

    let mut seen_tokens: HashSet<String> = HashSet::new();

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        // まず未ダウンロード画像を処理
        let pending: Vec<PendingImage> = state
            .job
            .as_ref()
            .unwrap()
            .current
            .as_ref()
            .unwrap()
            .pending_images
            .clone();
        if !pending.is_empty() {
            download_pending(client, state, output_dir, cookie, cancel, emit, totals);
            flush_records(state, output_dir, emit);
            if cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            continue;
        }

        let current = state.job.as_ref().unwrap().current.as_ref().unwrap();
        if current.enumeration_done {
            emit(Event::Log(format!(
                "チャンネル完了: {} — 投稿{}件 / 画像{}枚 / DL {} / スキップ {} / 失敗 {}",
                current.channel_name,
                current.posts_seen,
                current.images_found,
                current.downloaded,
                current.skipped,
                current.failed
            )));
            state.job.as_mut().unwrap().current = None;
            save_state(state).map_err(ChannelError::Fatal)?;
            return Ok(());
        }

        // 次ページ取得
        let token = current.next_token.clone().unwrap_or_default();
        if session.is_none() {
            let info = ChannelInfo {
                name: current.channel_name.clone(),
                id: current.channel_id.clone(),
                ..Default::default()
            };
            let input = current.input.clone();
            let sess = ChannelSession::reopen_for_resume(client, &input, info, cookie, emit)
                .map_err(ChannelError::Fatal)?;
            let profile = sess.info.profile(&input);
            update_registered_profile(state, &profile);
            emit(Event::ChannelProfile(profile));
            session = Some(sess);
        }
        let sess = session.as_ref().unwrap();
        std::thread::sleep(Duration::from_millis(250));
        match sess.fetch_page(client, &token, cookie, &seen_tokens) {
            Ok(page) => {
                seen_tokens.insert(token);
                resumed_token = false;
                let current = state.job.as_mut().unwrap().current.as_mut().unwrap();
                apply_page(current, page, max_posts);
                let (pages, posts, images) =
                    (current.pages, current.posts_seen, current.images_found);
                emit_progress(state, emit, 0);
                emit(Event::Log(format!(
                    "  {pages}ページ目: 投稿 累計{posts}件 / 画像 累計{images}枚"
                )));
                save_state(state).map_err(ChannelError::Fatal)?;
            }
            Err(e) => {
                if resumed_token {
                    // 保存していたtokenが失効した可能性。最初から列挙し直す
                    // （取得済み画像はURL/ハッシュ/既存ファイルで重複排除される）
                    emit(Event::Log(format!(
                        "再開位置からの取得に失敗（{e}）。最初から列挙し直します（取得済みはスキップ）"
                    )));
                    resumed_token = false;
                    let input = state
                        .job
                        .as_ref()
                        .unwrap()
                        .current
                        .as_ref()
                        .unwrap()
                        .input
                        .clone();
                    let mut sess = ChannelSession::open(client, &input, cookie, emit)
                        .map_err(ChannelError::Fatal)?;
                    let profile = sess.info.profile(&input);
                    update_registered_profile(state, &profile);
                    emit(Event::ChannelProfile(profile));
                    let current = state.job.as_mut().unwrap().current.as_mut().unwrap();
                    current.pages = 0;
                    current.posts_seen = 0;
                    current.processed_post_ids.clear();
                    if let Some(page) = sess.take_first_page() {
                        apply_page(current, page, max_posts);
                    }
                    session = Some(sess);
                    save_state(state).map_err(ChannelError::Fatal)?;
                } else {
                    return Err(ChannelError::Fatal(format!("continuation取得失敗: {e}")));
                }
            }
        }
    }
}

/// ページを current に反映する（投稿数・未DL画像・次token）。
fn apply_page(current: &mut CurrentChannel, page: Page, max_posts: usize) {
    current.pages += 1;
    let mut allowed_posts: Option<HashSet<String>> = None;
    if max_posts > 0 {
        let remaining = max_posts.saturating_sub(current.posts_seen);
        if page.post_ids.len() > remaining {
            allowed_posts = Some(page.post_ids.iter().take(remaining).cloned().collect());
        }
    }
    for id in &page.post_ids {
        if !current.processed_post_ids.contains(id) {
            current.processed_post_ids.push(id.clone());
        }
    }
    current.posts_seen += page.post_ids.len();
    if max_posts > 0 && current.posts_seen > max_posts {
        current.posts_seen = max_posts;
    }
    for image in page.images {
        if let Some(allowed) = &allowed_posts {
            if !allowed.contains(&image.post_id) {
                continue;
            }
        }
        current.images_found += 1;
        current.pending_images.push(PendingImage {
            post_id: image.post_id,
            published_text: image.published_text,
            index_in_post: image.index_in_post,
            images_in_post: image.images_in_post,
            source_url: image.source_url,
            original_url: image.original_url,
        });
    }
    match page.next_token {
        Some(token) if current.pages < MAX_PAGES => {
            if max_posts > 0 && current.posts_seen >= max_posts {
                current.enumeration_done = true;
                current.next_token = None;
            } else {
                current.next_token = Some(token);
            }
        }
        _ => {
            current.enumeration_done = true;
            current.next_token = None;
        }
    }
}

fn channel_folder_name(info: &ChannelInfo) -> String {
    if info.id.is_empty() {
        sanitize_filename(&info.name)
    } else {
        sanitize_filename(&format!("{} [{}]", info.name, info.id))
    }
}

fn channel_dir(state: &PersistedState, output_dir: &Path) -> PathBuf {
    let folder = &state
        .job
        .as_ref()
        .unwrap()
        .current
        .as_ref()
        .unwrap()
        .folder_name;
    output_dir.join(folder)
}

fn emit_progress(state: &PersistedState, emit: &dyn Fn(Event), active_downloads: usize) {
    if let Some(current) = state.job.as_ref().and_then(|j| j.current.as_ref()) {
        emit(Event::Progress(Stats {
            channel: current.channel_name.clone(),
            pages: current.pages,
            posts: current.posts_seen,
            images_found: current.images_found,
            downloaded: current.downloaded,
            skipped: current.skipped,
            failed: current.failed,
            active_downloads,
        }));
    }
}

/// 並列キューのイベント（開始／終了）。終了はワーカーから届く。
enum ParallelEvent<R> {
    Started,
    Finished(usize, R),
}

/// `count` 件の仕事を最大 `parallel` 件同時で実行する（v1.3.0）。
/// 結果の反映は呼び出し側スレッド（on_event）だけで行うため、
/// 状態更新や進捗表示は直列に保たれる。キャンセル時は未開始の
/// 仕事を始めずに終わる（実行中のものは完了まで待つ）。
fn run_parallel_queue<R: Send>(
    count: usize,
    parallel: usize,
    cancel: &AtomicBool,
    work: &(dyn Fn(usize) -> R + Sync),
    on_event: &mut dyn FnMut(ParallelEvent<R>),
) {
    if count == 0 {
        return;
    }
    let workers = parallel.clamp(1, count);
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<ParallelEvent<R>>();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let tx = tx.clone();
            let next = &next;
            scope.spawn(move || loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let idx = next.fetch_add(1, Ordering::Relaxed);
                if idx >= count {
                    break;
                }
                if tx.send(ParallelEvent::Started).is_err() {
                    break;
                }
                let result = work(idx);
                if tx.send(ParallelEvent::Finished(idx, result)).is_err() {
                    break;
                }
            });
        }
        drop(tx);
        while let Ok(event) = rx.recv() {
            on_event(event);
        }
    });
}

/// 重複排除インデックス（並列ワーカー間で共有し、短時間だけロックする）。
type SharedIndices = Arc<Mutex<(HashMap<String, String>, HashMap<String, String>)>>;

/// 未ダウンロード画像を並列処理する（v1.3.0）。
/// 画像ファイルの取得・変換だけを並列化し、投稿列挙（continuation取得）は
/// 従来どおり直列のままなので、並列数を上げても列挙側の負荷は増えない。
/// 成功/スキップ/失敗したものは pending から外す（失敗分は再実行時の
/// 列挙で再び拾われ、再試行される）。
#[allow(clippy::too_many_arguments)]
fn download_pending(
    client: &reqwest::blocking::Client,
    state: &mut PersistedState,
    output_dir: &Path,
    cookie: Option<&str>,
    cancel: &AtomicBool,
    emit: &dyn Fn(Event),
    totals: &mut Totals,
) {
    let channel_dir = channel_dir(state, output_dir);
    if let Err(e) = std::fs::create_dir_all(&channel_dir) {
        emit(Event::Log(format!("フォルダ作成失敗: {e}")));
        return;
    }
    let pending: Vec<PendingImage> = state
        .job
        .as_ref()
        .unwrap()
        .current
        .as_ref()
        .unwrap()
        .pending_images
        .clone();
    if pending.is_empty() {
        return;
    }
    let formats = state
        .job
        .as_ref()
        .map(|j| j.formats.clone())
        .unwrap_or_default();
    let parallel = normalize_parallel_downloads(
        state
            .job
            .as_ref()
            .map(|j| j.parallel_downloads)
            .unwrap_or_default(),
    );
    let indices: SharedIndices = Arc::new(Mutex::new((
        state.image_url_index.clone(),
        state.hash_index.clone(),
    )));

    let work = |idx: usize| {
        download_one(
            client,
            &indices,
            output_dir,
            &channel_dir,
            &pending[idx],
            cookie,
            &formats,
            idx,
        )
    };

    let mut active = 0usize;
    let mut finished = 0usize;
    // 耐久保存（fsync付き）は重いので、途中保存は2秒に1回まで間引く。
    // キュー終了時・チャンネル終了時・ジョブ終了時には必ず保存する。
    let mut last_state_save: Option<Instant> = None;
    run_parallel_queue(
        pending.len(),
        parallel,
        cancel,
        &work,
        &mut |event| match event {
            ParallelEvent::Started => {
                active += 1;
                emit_progress(state, emit, active);
            }
            ParallelEvent::Finished(idx, (outcome, logs)) => {
                active = active.saturating_sub(1);
                finished += 1;
                for log in logs {
                    emit(Event::Log(log));
                }
                let image = &pending[idx];
                let current = state.job.as_mut().unwrap().current.as_mut().unwrap();
                match outcome {
                    Ok((kind, saved_rel)) => {
                        match kind {
                            OutcomeKind::Downloaded => {
                                current.downloaded += 1;
                                totals.downloaded += 1;
                            }
                            OutcomeKind::Skipped => {
                                current.skipped += 1;
                                totals.skipped += 1;
                            }
                        }
                        current
                            .pending_images
                            .retain(|p| p.original_url != image.original_url);
                        current.records_buffer.push(make_record(image, &saved_rel));
                    }
                    Err(e) => {
                        current.failed += 1;
                        totals.failed += 1;
                        emit(Event::Log(format!(
                            "  DL失敗: {} ({e})",
                            image.original_url
                        )));
                        current
                            .pending_images
                            .retain(|p| p.original_url != image.original_url);
                    }
                }
                emit_progress(state, emit, active);
                // インデックスを状態へ戻してから保存する（10件ごと＋最後）。
                // 毎件コピーすると大きなインデックスで重くなるため間引く。
                // 途中終了しても既存ファイル確認で重複は防げる。
                let buffered = state
                    .job
                    .as_ref()
                    .and_then(|j| j.current.as_ref())
                    .map(|c| c.records_buffer.len())
                    .unwrap_or(0);
                let due = last_state_save
                    .map(|t| t.elapsed() >= Duration::from_secs(2))
                    .unwrap_or(true);
                if (finished.is_multiple_of(10) || buffered >= 10) && due {
                    merge_indices(state, &indices);
                    let _ = save_state(state);
                    last_state_save = Some(Instant::now());
                }
                if buffered >= 10 {
                    flush_records(state, output_dir, emit);
                }
            }
        },
    );
    merge_indices(state, &indices);
    emit_progress(state, emit, 0);
    let _ = save_state(state);
}

/// 共有インデックスを状態へ書き戻す。
fn merge_indices(state: &mut PersistedState, indices: &SharedIndices) {
    if let Ok(guard) = indices.lock() {
        state.image_url_index = guard.0.clone();
        state.hash_index = guard.1.clone();
    }
}

/// 状態内の投稿レコードを posts.csv / posts.json へマージ保存する。
fn flush_records(state: &mut PersistedState, output_dir: &Path, emit: &dyn Fn(Event)) {
    let Some(current) = state.job.as_mut().and_then(|j| j.current.as_mut()) else {
        return;
    };
    if current.records_buffer.is_empty() {
        return;
    }
    let records = std::mem::take(&mut current.records_buffer);
    let channel_dir = output_dir.join(current.folder_name.clone());
    match merge_and_write(&channel_dir, &records) {
        Ok(n) => emit(Event::Log(format!(
            "投稿情報を保存: posts.csv / posts.json（{n}件）"
        ))),
        Err(e) => {
            emit(Event::Log(format!("投稿情報の保存に失敗: {e}")));
            // 失敗したらバッファに戻して次回再試行
            if let Some(current) = state.job.as_mut().and_then(|j| j.current.as_mut()) {
                current.records_buffer = records;
            }
        }
    }
    let _ = save_state(state);
}

enum OutcomeKind {
    Downloaded,
    Skipped,
}

fn make_record(image: &PendingImage, saved_rel: &str) -> PostRecord {
    PostRecord {
        post_id: image.post_id.clone(),
        published_text: image.published_text.clone(),
        published_date_approx: approx_published_date(&image.published_text).unwrap_or_default(),
        post_url: format!("https://www.youtube.com/post/{}", image.post_id),
        source_image_url: image.source_url.clone(),
        original_image_url: image.original_url.clone(),
        saved_path: saved_rel.to_string(),
        downloaded_at: chrono::Local::now().to_rfc3339(),
        saved_format: Path::new(saved_rel)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default(),
    }
}

/// 投稿ごとのサブフォルダ名: 推定日付_投稿ID（日付不明なら投稿IDのみ）
fn post_folder_name(image: &PendingImage) -> String {
    match approx_published_date(&image.published_text) {
        Some(date) => sanitize_filename(&format!("{date}_{}", image.post_id)),
        None => sanitize_filename(&image.post_id),
    }
}

fn file_stem(image: &PendingImage) -> String {
    format!(
        "{:02}_{}",
        image.index_in_post,
        image_id_slug(&image.original_url)
    )
}

/// 保存先フォルダとファイル名（拡張子なし）を決める。
/// 画像1枚だけの投稿は投稿フォルダを作らず、チャンネルフォルダ直下に
/// `推定投稿日_投稿ID_連番_画像ID` で保存する。2枚以上（総数不明の
/// 旧状態ファイル再開分を含む）は従来どおり投稿フォルダ内へ保存する。
fn save_target(channel_dir: &Path, image: &PendingImage) -> (PathBuf, String) {
    if image.images_in_post == 1 {
        (
            channel_dir.to_path_buf(),
            format!("{}_{}", post_folder_name(image), file_stem(image)),
        )
    } else {
        (channel_dir.join(post_folder_name(image)), file_stem(image))
    }
}

/// 既存ファイル確認の候補（新形式の保存先＋旧形式の投稿フォルダ内）。
/// 旧版で投稿フォルダ内に保存済みの1枚投稿を再ダウンロードしないため、
/// 両方を確認する。
fn existing_candidates(channel_dir: &Path, image: &PendingImage) -> Vec<(PathBuf, String)> {
    let target = save_target(channel_dir, image);
    let legacy = (channel_dir.join(post_folder_name(image)), file_stem(image));
    if target == legacy {
        vec![target]
    } else {
        vec![target, legacy]
    }
}

/// 形式別インデックスキー（v2）。v1のキーは形式なし。
fn index_key(base: &str, ext: &str) -> String {
    format!("{base}|{ext}")
}

fn path_ext(rel: &str) -> String {
    Path::new(rel)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// 希望形式のファイルが既にインデックスにあるか探す。
/// candidates が None（両方オリジナル）なら形式を問わない。
/// 存在し、かつ空でないファイルか（フリーズで残ったゼロバイトを
/// 「取得済み」と誤認して再取得しなくなるのを防ぐ）。
fn is_nonempty_file(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

fn lookup_index(
    index: &std::collections::HashMap<String, String>,
    base: &str,
    candidates: &Option<Vec<&str>>,
    output_dir: &Path,
) -> Option<String> {
    match candidates {
        Some(exts) => {
            for ext in exts {
                if let Some(rel) = index.get(&index_key(base, ext)) {
                    if is_nonempty_file(&output_dir.join(rel)) {
                        return Some(rel.clone());
                    }
                }
            }
            // v1形式のキー（形式なし）: 拡張子が希望形式と一致する場合のみ有効
            if let Some(rel) = index.get(base) {
                if exts.contains(&path_ext(rel).as_str()) && is_nonempty_file(&output_dir.join(rel))
                {
                    return Some(rel.clone());
                }
            }
            None
        }
        None => {
            // 形式不問: v1キーと、"{base}|{ext}" のどちらでもよい
            if let Some(rel) = index.get(base) {
                if is_nonempty_file(&output_dir.join(rel)) {
                    return Some(rel.clone());
                }
            }
            let prefix = format!("{base}|");
            for (k, rel) in index.iter() {
                if k.starts_with(&prefix) && is_nonempty_file(&output_dir.join(rel)) {
                    return Some(rel.clone());
                }
            }
            None
        }
    }
}

/// 1枚ダウンロード（重複排除・形式変換込み。並列ワーカーから呼ばれる）。
/// 戻り値は ((種別, チャンネルフォルダからの相対パス) or エラー, ログ行)。
/// インデックスの読み書きだけ短時間ロックし、取得・変換はロック外で行う。
/// 一時ファイル名には unique を入れて、同一投稿の重複が同時に走っても
/// ぶつからないようにする。
#[allow(clippy::too_many_arguments)]
fn download_one(
    client: &reqwest::blocking::Client,
    indices: &SharedIndices,
    output_dir: &Path,
    channel_dir: &Path,
    image: &PendingImage,
    cookie: Option<&str>,
    formats: &FormatSettings,
    unique: usize,
) -> (Result<(OutcomeKind, String), String>, Vec<String>) {
    let mut logs: Vec<String> = Vec::new();
    let result = download_one_inner(
        client,
        indices,
        output_dir,
        channel_dir,
        image,
        cookie,
        formats,
        unique,
        &mut logs,
    );
    (result, logs)
}

#[allow(clippy::too_many_arguments)]
fn download_one_inner(
    client: &reqwest::blocking::Client,
    indices: &SharedIndices,
    output_dir: &Path,
    channel_dir: &Path,
    image: &PendingImage,
    cookie: Option<&str>,
    formats: &FormatSettings,
    unique: usize,
    logs: &mut Vec<String>,
) -> Result<(OutcomeKind, String), String> {
    let candidates = formats.candidate_exts();

    // 1) URLインデックス（希望形式のものだけ。形式を変えた再実行では新規保存される）
    {
        let guard = indices.lock().unwrap();
        if let Some(rel) = lookup_index(&guard.0, &image.original_url, &candidates, output_dir) {
            return Ok((
                OutcomeKind::Skipped,
                rel_to_channel(&rel, channel_dir, output_dir),
            ));
        }
    }

    let (post_dir, stem) = save_target(channel_dir, image);

    // 2) 既存ファイル（新形式の保存先と旧形式の投稿フォルダ内、希望形式のもの）
    for (dir, cand_stem) in existing_candidates(channel_dir, image) {
        if let Some(existing) = existing_file(&dir, &cand_stem, &candidates) {
            let rel = rel_path(output_dir, &existing);
            register(indices, image, &existing, &rel);
            return Ok((
                OutcomeKind::Skipped,
                rel_to_channel(&rel, channel_dir, output_dir),
            ));
        }
    }
    std::fs::create_dir_all(&post_dir).map_err(|e| format!("フォルダ作成失敗: {e}"))?;

    // ダウンロード（リトライ付き。429/403は待機してから再試行）
    let part_name = format!("{stem}.{unique}.part");
    let mut last_err = String::new();
    for attempt in 0..3u64 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(2 * attempt));
        }
        match try_download_once(client, image, &post_dir, &part_name, cookie) {
            Ok(part_path) => {
                // 形式変換（判定のため全体を読む。コミュニティ画像は通常数MB以下）
                let data = std::fs::read(&part_path).unwrap_or_default();
                let (final_src, ext, converted) = match convert(&part_path, &data, formats) {
                    Ok(ConvertOutcome::Converted(conv_path)) => {
                        let ext = conv_path
                            .extension()
                            .map(|e| e.to_string_lossy().to_ascii_lowercase())
                            .unwrap_or_default();
                        (conv_path, ext, true)
                    }
                    Ok(ConvertOutcome::NotNeeded) => {
                        let ext = detect_extension(&data[..data.len().min(16)], "").to_string();
                        (part_path.clone(), ext, false)
                    }
                    Err(e) => {
                        logs.push(format!(
                            "  警告: 形式変換に失敗したためオリジナルを保存します: {} ({e})",
                            image.original_url
                        ));
                        let ext = detect_extension(&data[..data.len().min(16)], "").to_string();
                        (part_path.clone(), ext, false)
                    }
                };

                // 3) ハッシュ重複チェックと最終配置（保存形式ごとに判定）。
                // 同じ内容・同じ保存先が並列で競合しても、ここを直列化して
                // 二重保存しない。
                let hash = sha256_file(&final_src).unwrap_or_default();
                let final_path = post_dir.join(format!("{stem}.{ext}"));
                let mut guard = indices.lock().unwrap();
                if !hash.is_empty() {
                    if let Some(rel) =
                        lookup_index(&guard.1, &hash, &Some(vec![ext.as_str()]), output_dir)
                    {
                        drop(guard);
                        let _ = std::fs::remove_file(&final_src);
                        let _ = std::fs::remove_file(&part_path);
                        let mut guard = indices.lock().unwrap();
                        guard
                            .0
                            .insert(index_key(&image.original_url, &ext), rel.clone());
                        return Ok((
                            OutcomeKind::Skipped,
                            rel_to_channel(&rel, channel_dir, output_dir),
                        ));
                    }
                }
                if is_nonempty_file(&final_path) {
                    let rel = rel_path(output_dir, &final_path);
                    drop(guard);
                    let _ = std::fs::remove_file(&final_src);
                    let _ = std::fs::remove_file(&part_path);
                    register(indices, image, &final_path, &rel);
                    return Ok((
                        OutcomeKind::Skipped,
                        rel_to_channel(&rel, channel_dir, output_dir),
                    ));
                }
                crate::durable::sync_file(&final_src)?;
                crate::durable::replace_file(&final_src, &final_path)?;
                if converted {
                    let _ = std::fs::remove_file(&part_path);
                }
                let rel = rel_path(output_dir, &final_path);
                guard
                    .0
                    .insert(index_key(&image.original_url, &ext), rel.clone());
                if !hash.is_empty() {
                    guard.1.insert(index_key(&hash, &ext), rel.clone());
                }
                return Ok((
                    OutcomeKind::Downloaded,
                    rel_to_channel(&rel, channel_dir, output_dir),
                ));
            }
            Err(e) => {
                let rate_limited = e.contains("429") || e.contains("403");
                last_err = e;
                if rate_limited {
                    std::thread::sleep(Duration::from_secs(10));
                }
            }
        }
    }
    Err(last_err)
}

fn register(indices: &SharedIndices, image: &PendingImage, path: &Path, rel: &str) {
    let ext = path_ext(rel);
    let hash = sha256_file(path).ok();
    let mut guard = indices.lock().unwrap();
    guard
        .0
        .insert(index_key(&image.original_url, &ext), rel.to_string());
    if let Some(hash) = hash {
        guard
            .1
            .entry(index_key(&hash, &ext))
            .or_insert_with(|| rel.to_string());
    }
}

/// output_dir からの相対パス（区切りは / に統一）
fn rel_path(base: &Path, path: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// output相対パスをチャンネルフォルダ相対に変換する。
fn rel_to_channel(rel: &str, channel_dir: &Path, output_dir: &Path) -> String {
    let channel_rel = rel_path(output_dir, channel_dir);
    if let Some(rest) = rel.strip_prefix(&format!("{channel_rel}/")) {
        rest.to_string()
    } else {
        format!("../{rel}")
    }
}

fn existing_file(dir: &Path, stem: &str, candidates: &Option<Vec<&str>>) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.file_stem().map(|s| s == stem).unwrap_or(false) {
            continue;
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "part" || ext.is_empty() {
            continue;
        }
        if !is_nonempty_file(&path) {
            continue;
        }
        // 変換途中ファイル（stem.conv.<ext>）は stem が一致しないので除外済み
        match candidates {
            Some(exts) => {
                if exts.contains(&ext.as_str()) {
                    return Some(path);
                }
            }
            None => return Some(path),
        }
    }
    None
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn try_download_once(
    client: &reqwest::blocking::Client,
    image: &PendingImage,
    dir: &Path,
    part_name: &str,
    cookie: Option<&str>,
) -> Result<PathBuf, String> {
    let mut req = client.get(&image.original_url);
    if let Some(c) = cookie {
        if !c.trim().is_empty() {
            req = req.header("Cookie", c.trim());
        }
    }
    let mut resp = req.send().map_err(|e| e.to_string())?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("HTTP {status}"));
    }
    let part_path = dir.join(part_name);
    let mut written = 0u64;
    {
        let mut file =
            std::fs::File::create(&part_path).map_err(|e| format!("ファイル作成失敗: {e}"))?;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = resp.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            written += n as u64;
            file.write_all(&buf[..n])
                .map_err(|e| format!("書き込み失敗: {e}"))?;
        }
        // フリーズでゼロ埋め・欠けた画像が最終配置されないよう書き切る
        file.sync_all()
            .map_err(|e| format!("書き込み同期失敗: {e}"))?;
    }
    if written == 0 {
        let _ = std::fs::remove_file(&part_path);
        return Err("空のレスポンス".to_string());
    }
    Ok(part_path)
}

#[allow(dead_code)]
fn detect_extension_from_file(path: &Path) -> &'static str {
    let mut head = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open(path) {
        let _ = f.read(&mut head);
    }
    detect_extension(&head, "")
}

/// マジックバイト優先、次にContent-Typeで拡張子を決める。
pub fn detect_extension(head: &[u8], content_type: &str) -> &'static str {
    if let Some(ext) = detect_ext(head) {
        return ext;
    }
    match content_type.split(';').next().unwrap_or("").trim() {
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/avif" => "avif",
        "image/bmp" => "bmp",
        "image/jxl" => "jxl",
        _ => "jpg",
    }
}

// PostImage は youtube 側の型。pending 変換で使うため参照を残す。
#[allow(dead_code)]
fn _assert_post_image(_: &PostImage) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions() {
        assert_eq!(detect_extension(&[0xFF, 0xD8, 0xFF, 0xE0], ""), "jpg");
        assert_eq!(detect_extension(b"\x89PNG\r\n", ""), "png");
        assert_eq!(detect_extension(b"GIF89a", ""), "gif");
        assert_eq!(detect_extension(b"RIFF\0\0\0\0WEBP", ""), "webp");
        assert_eq!(detect_extension(b"????", "image/png"), "png");
        assert_eq!(detect_extension(b"????", ""), "jpg");
    }

    #[test]
    fn hash_dedup_index() {
        let dir = std::env::temp_dir().join(format!("ycd-hash-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.jpg");
        let b = dir.join("b.jpg");
        std::fs::write(&a, b"same-content").unwrap();
        std::fs::write(&b, b"same-content").unwrap();
        assert_eq!(sha256_file(&a).unwrap(), sha256_file(&b).unwrap());
        std::fs::write(&b, b"different").unwrap();
        assert_ne!(sha256_file(&a).unwrap(), sha256_file(&b).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_aware_index_lookup() {
        let dir = std::env::temp_dir().join(format!("ycd-index-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("ch/post")).unwrap();
        std::fs::write(dir.join("ch/post/01_a.jpg"), b"x").unwrap();
        std::fs::write(dir.join("ch/post/01_a.png"), b"y").unwrap();
        let mut index = std::collections::HashMap::new();
        // v1形式キー（jpg保存済み）
        index.insert(
            "https://example.com/a=s0".to_string(),
            "ch/post/01_a.jpg".to_string(),
        );
        // v2形式キー（png保存済み）
        index.insert(
            "https://example.com/a=s0|png".to_string(),
            "ch/post/01_a.png".to_string(),
        );
        // JPG希望 → v1キーが効く
        assert_eq!(
            lookup_index(&index, "https://example.com/a=s0", &Some(vec!["jpg"]), &dir).as_deref(),
            Some("ch/post/01_a.jpg")
        );
        // PNG希望 → v2キーが効く
        assert_eq!(
            lookup_index(&index, "https://example.com/a=s0", &Some(vec!["png"]), &dir).as_deref(),
            Some("ch/post/01_a.png")
        );
        // WebP希望 → どちらも効かず新規保存される
        assert_eq!(
            lookup_index(
                &index,
                "https://example.com/a=s0",
                &Some(vec!["webp"]),
                &dir
            ),
            None
        );
        // オリジナル希望 → 何かあればスキップ
        assert!(lookup_index(&index, "https://example.com/a=s0", &None, &dir).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
    fn pending(images_in_post: usize, index_in_post: usize) -> PendingImage {
        PendingImage {
            post_id: "UgkxTEST123".to_string(),
            published_text: "3 days ago".to_string(),
            index_in_post,
            images_in_post,
            source_url: "https://yt3.ggpht.com/aaa=s640".to_string(),
            original_url: "https://yt3.ggpht.com/aaa=s0".to_string(),
        }
    }

    #[test]
    fn single_image_post_saves_to_channel_root() {
        let channel = Path::new("/out/Channel [UCx]");
        let image = pending(1, 1);
        let (dir, stem) = save_target(channel, &image);
        assert_eq!(dir, channel);
        // 推定投稿日_投稿ID_連番_画像ID
        assert!(stem.ends_with("_UgkxTEST123_01_aaa"), "stem={stem}");
        assert_eq!(stem.matches('_').count(), 3, "stem={stem}");
    }

    #[test]
    fn multi_image_post_saves_to_post_folder() {
        let channel = Path::new("/out/Channel [UCx]");
        for index in [1, 2] {
            let image = pending(2, index);
            let (dir, stem) = save_target(channel, &image);
            assert_eq!(dir.parent(), Some(channel));
            assert!(dir
                .file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with("_UgkxTEST123"));
            assert_eq!(stem, format!("{index:02}_aaa"));
        }
        // 総数不明（旧状態ファイル再開分）は従来どおり投稿フォルダ
        let (dir, _) = save_target(channel, &pending(0, 1));
        assert_ne!(dir, channel);
    }

    #[test]
    fn legacy_post_folder_file_is_detected_as_existing() {
        let dir = std::env::temp_dir().join(format!("ycd-legacy-test-{}", std::process::id()));
        let channel = dir.join("Channel [UCx]");
        let image = pending(1, 1);
        // 旧形式: 投稿フォルダ内に 01_aaa.jpg が既にある
        let legacy_dir = channel.join(post_folder_name(&image));
        std::fs::create_dir_all(&legacy_dir).unwrap();
        std::fs::write(legacy_dir.join("01_aaa.jpg"), b"x").unwrap();
        let mut found = None;
        for (cand_dir, cand_stem) in existing_candidates(&channel, &image) {
            if let Some(existing) = existing_file(&cand_dir, &cand_stem, &None) {
                found = Some(existing);
                break;
            }
        }
        assert_eq!(found, Some(legacy_dir.join("01_aaa.jpg")));
        // 新形式の直下ファイルも検出される
        let (target_dir, target_stem) = save_target(&channel, &image);
        std::fs::write(target_dir.join(format!("{target_stem}.png")), b"y").unwrap();
        let (first_dir, first_stem) = existing_candidates(&channel, &image)[0].clone();
        assert_eq!(
            existing_file(&first_dir, &first_stem, &Some(vec!["png"])),
            Some(target_dir.join(format!("{target_stem}.png")))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn record_saved_path_matches_actual_location() {
        let channel = Path::new("/out/Channel [UCx]");
        let image = pending(1, 1);
        let (dir, stem) = save_target(channel, &image);
        let saved_rel = rel_to_channel(
            &rel_path(Path::new("/out"), &dir.join(format!("{stem}.jpg"))),
            channel,
            Path::new("/out"),
        );
        // チャンネル直下なので相対パスにフォルダ区切りを含まない
        assert!(!saved_rel.contains('/'), "saved_rel={saved_rel}");
        let record = make_record(&image, &saved_rel);
        assert_eq!(record.saved_path, saved_rel);
        assert_eq!(record.saved_format, "jpg");
    }

    #[test]
    fn parallel_queue_runs_concurrently_up_to_limit() {
        // 並列4で12件（各50ms）が実際に同時実行され、上限を超えないこと
        let cancel = AtomicBool::new(false);
        let active = AtomicUsize::new(0);
        let max_active = AtomicUsize::new(0);
        let work = |idx: usize| {
            let now = active.fetch_add(1, Ordering::SeqCst) + 1;
            max_active.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(50));
            active.fetch_sub(1, Ordering::SeqCst);
            idx
        };
        let mut started = 0usize;
        let mut finished: Vec<usize> = Vec::new();
        let mut active_seen = 0usize;
        let mut max_active_seen = 0usize;
        let started_at = std::time::Instant::now();
        run_parallel_queue(12, 4, &cancel, &work, &mut |event| match event {
            ParallelEvent::Started => {
                started += 1;
                active_seen += 1;
                max_active_seen = max_active_seen.max(active_seen);
            }
            ParallelEvent::Finished(_, idx) => {
                active_seen -= 1;
                finished.push(idx);
            }
        });
        let elapsed = started_at.elapsed();
        assert_eq!(started, 12);
        finished.sort_unstable();
        assert_eq!(finished, (0..12).collect::<Vec<_>>());
        let max = max_active.load(Ordering::SeqCst);
        assert!((2..=4).contains(&max), "max concurrent={max}");
        assert!(max_active_seen <= 4, "coordinator active={max_active_seen}");
        // 直列なら600ms以上。並列4なら大きく下回る
        assert!(elapsed < Duration::from_millis(450), "elapsed={elapsed:?}");
    }

    #[test]
    fn parallel_queue_cancel_stops_new_work() {
        let cancel = AtomicBool::new(true);
        let work = |idx: usize| idx;
        let mut events = 0usize;
        run_parallel_queue(10, 4, &cancel, &work, &mut |_| events += 1);
        assert_eq!(events, 0);
    }

    #[test]
    fn register_and_update_profile() {
        let mut state = PersistedState::default();
        ensure_registered(
            &mut state,
            &["@YouTube".to_string(), "@YouTube".to_string()],
        );
        assert_eq!(state.settings.channels.len(), 1);
        assert!(!state.settings.channels[0].has_profile());
        let profile = crate::ChannelProfile {
            input: "@YouTube".to_string(),
            handle: "@YouTube".to_string(),
            display_name: "YouTube".to_string(),
            channel_id: "UCBR8-60-B28hp2BmDPdntcQ".to_string(),
            avatar_url: "https://example.com/avatar".to_string(),
            banner_url: "https://example.com/banner".to_string(),
        };
        update_registered_profile(&mut state, &profile);
        assert_eq!(state.settings.channels.len(), 1);
        assert!(state.settings.channels[0].has_profile());
        assert_eq!(state.settings.channels[0].display_name, "YouTube");
        // 入力が違ってもチャンネルID一致で同じ登録を更新する
        let mut profile2 = profile.clone();
        profile2.input = "UCBR8-60-B28hp2BmDPdntcQ".to_string();
        profile2.display_name = "YouTube Official".to_string();
        update_registered_profile(&mut state, &profile2);
        assert_eq!(state.settings.channels.len(), 1);
        assert_eq!(state.settings.channels[0].display_name, "YouTube Official");
    }
    #[test]
    fn register_japanese_handle_no_duplicates() {
        // エンコード形URL・デコード形・@形で入れても1件だけ登録される
        let encoded = "%E3%82%86%E3%82%8B%E8%A8%80%E8%AA%9E%E5%AD%A6%E3%83%A9%E3%82%B8%E3%82%AA";
        let mut state = PersistedState::default();
        ensure_registered(
            &mut state,
            &[
                format!("https://www.youtube.com/@{encoded}"),
                "@ゆる言語学ラジオ".to_string(),
                "ゆる言語学ラジオ".to_string(),
            ],
        );
        assert_eq!(state.settings.channels.len(), 1);
        assert_eq!(state.settings.channels[0].input, "@ゆる言語学ラジオ");
        // エンコード形ハンドルのプロフィールでも同じ登録を更新する
        update_registered_profile(
            &mut state,
            &crate::ChannelProfile {
                input: format!("@{encoded}"),
                handle: format!("@{encoded}"),
                display_name: "ゆる言語学ラジオ".to_string(),
                channel_id: "UCxxxxxxxxxxxxxxxxxxxxxx".to_string(),
                avatar_url: "https://example.com/avatar".to_string(),
                banner_url: String::new(),
            },
        );
        assert_eq!(state.settings.channels.len(), 1);
        assert_eq!(state.settings.channels[0].handle, "@ゆる言語学ラジオ");
    }
}
