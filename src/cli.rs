//! CLIモード: GUIなしで同じ処理を実行する（検証・自動化用）。

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::format::{AnimFormat, FormatSettings, ImageFormat};
use crate::i18n::{LanguageSetting, Translations};
use crate::job::run_job;
use crate::{Event, JobConfig};

// ヘルプ本文は言語ファイル（cli.usage）から取得する。

/// 引数を解釈して実行する。戻り値は終了コード。
pub fn run(args: &[String]) -> i32 {
    // 表示言語: --lang 指定 > GUI設定 > System language
    let mut language = crate::state::load_state().settings.language;
    let mut lang_error = false;
    let mut j = 0;
    while j < args.len() {
        if args[j] == "--lang" {
            match args.get(j + 1).and_then(|v| LanguageSetting::parse(v)) {
                Some(v) => language = v,
                None => lang_error = true,
            }
        }
        j += 1;
    }
    let tr = Translations::load(language);
    if lang_error {
        eprintln!("{}", tr.t("cli.err.lang"));
        return 2;
    }

    let mut channels: Vec<String> = Vec::new();
    let mut resume = false;
    let mut all_registered = false;
    let mut output = PathBuf::from("downloads");
    let mut max_posts = 0usize;
    // 形式設定はGUI設定を既定とし、CLIフラグで上書きする
    let mut formats: FormatSettings = crate::state::load_state().settings.formats;
    // 並列ダウンロード数もGUI設定を既定とし、--parallelで上書きする
    let mut parallel: Option<usize> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print!("{}", tr.t("cli.usage"));
                return 0;
            }
            "--lang" => {
                // 上で解釈済み。値を読み飛ばす
                i += 1;
            }
            "-o" | "--output" => {
                i += 1;
                match args.get(i) {
                    Some(v) => output = PathBuf::from(v),
                    None => {
                        eprintln!("{}", tr.t("cli.err.output"));
                        return 2;
                    }
                }
            }
            "--max-posts" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<usize>().ok()) {
                    Some(v) => max_posts = v,
                    None => {
                        eprintln!("{}", tr.t("cli.err.max_posts"));
                        return 2;
                    }
                }
            }
            "--image-format" => {
                i += 1;
                match args.get(i).and_then(|v| ImageFormat::parse(v)) {
                    Some(v) => formats.image_format = v,
                    None => {
                        eprintln!("{}", tr.t("cli.err.image_format"));
                        return 2;
                    }
                }
            }
            "--anim-format" => {
                i += 1;
                match args.get(i).and_then(|v| AnimFormat::parse(v)) {
                    Some(v) => formats.anim_format = v,
                    None => {
                        eprintln!("{}", tr.t("cli.err.anim_format"));
                        return 2;
                    }
                }
            }
            "--quality" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<u8>().ok()) {
                    Some(v) if (1..=100).contains(&v) => formats.quality = v,
                    _ => {
                        eprintln!("{}", tr.t("cli.err.quality"));
                        return 2;
                    }
                }
            }
            "--ffmpeg" => {
                i += 1;
                match args.get(i) {
                    Some(v) => formats.ffmpeg_path = v.clone(),
                    None => {
                        eprintln!("{}", tr.t("cli.err.ffmpeg"));
                        return 2;
                    }
                }
            }
            "--parallel" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<usize>().ok()) {
                    Some(v) if (1..=crate::state::MAX_PARALLEL_DOWNLOADS).contains(&v) => {
                        parallel = Some(v)
                    }
                    _ => {
                        eprintln!("{}", tr.t("cli.err.parallel"));
                        return 2;
                    }
                }
            }
            "--resume" => resume = true,
            "--all" => all_registered = true,
            other if other.starts_with('-') && !other.starts_with("@") => {
                eprintln!(
                    "{}\n\n{}",
                    tr.tf("cli.err.unknown_option", &[("option", other.to_string())]),
                    tr.t("cli.usage")
                );
                return 2;
            }
            other => channels.push(other.to_string()),
        }
        i += 1;
    }

    let cookie = std::env::var("YTCD_COOKIE")
        .ok()
        .filter(|c| !c.trim().is_empty());

    if resume {
        let cancel = AtomicBool::new(false);
        let exit_code = std::cell::Cell::new(0);
        let found =
            crate::job::resume_job(cookie.as_deref(), parallel, &cancel, &|event| match event {
                Event::Log(msg) => println!("{msg}"),
                Event::Progress(_) | Event::ChannelProfile(_) => {}
                Event::Finished { ok, message } => {
                    println!("{message}");
                    if !ok {
                        exit_code.set(1);
                    }
                }
            });
        if !found {
            println!("{}", tr.t("cli.no_unfinished"));
            return 0;
        }
        return exit_code.get();
    }

    if all_registered {
        let state = crate::state::load_state();
        channels = state
            .settings
            .channels
            .iter()
            .filter(|c| c.enabled)
            .map(|c| c.input.clone())
            .collect();
        if channels.is_empty() {
            eprintln!("{}", tr.t("cli.err.no_registered"));
            return 2;
        }
    }

    if channels.is_empty() {
        eprintln!("{}\n\n{}", tr.t("cli.err.no_channels"), tr.t("cli.usage"));
        return 2;
    }

    let config = JobConfig {
        channels,
        output_dir: output,
        cookie,
        max_posts,
        formats: formats.normalized(),
        parallel_downloads: parallel
            .unwrap_or_else(|| crate::state::load_state().settings.parallel_downloads),
    };
    let cancel = AtomicBool::new(false);
    let exit_code = std::cell::Cell::new(0);
    run_job(&config, &cancel, &|event| match event {
        Event::Log(msg) => println!("{msg}"),
        Event::Progress(_) | Event::ChannelProfile(_) => {}
        Event::Finished { ok, message } => {
            println!("{message}");
            if !ok {
                exit_code.set(1);
            }
        }
    });
    exit_code.get()
}
