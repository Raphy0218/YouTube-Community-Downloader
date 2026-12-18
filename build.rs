//! Windows exe（GUI・CLI両方）にアイコンを埋め込む。
//! Linux等でのビルド・テストでは何もしない。

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/locales");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "YouTube Community Downloader");
        res.set("FileDescription", "YouTube Community Downloader");
        if let Err(e) = res.compile() {
            panic!("アイコンリソースの埋め込みに失敗: {e}");
        }
    }
}
