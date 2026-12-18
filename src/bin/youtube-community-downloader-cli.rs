//! CLI版エントリポイント（コンソール表示あり）。
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(youtube_community_downloader::cli::run(&args));
}
