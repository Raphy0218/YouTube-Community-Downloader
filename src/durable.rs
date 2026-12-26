//! フリーズ・電源断でも壊れにくいファイル保存。
//!
//! 旧方式は「一時ファイルへ書く（fsyncなし）→ Windowsでは旧ファイルを
//! 消してからrename」だったため、書き込み途中でPCが止まると
//! ゼロ埋め・欠けたファイルが残り、旧ファイルも消えている窓があった。
//! ここでは次を徹底する:
//! - 一時ファイルへ書いて `sync_all`（fsync）してから置き換える
//! - Windowsの置き換えは `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)`
//!   で行い、旧ファイルを先に消さない
//! - バックアップ（.bak=最新ミラー、.bak2=直前世代）も同じ方式で書く
//! - 壊れたファイルは上書きせず `.corrupt-<日時>` へ退避する

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// `path` の隣に置く一時ファイル名（並行保存でも衝突しない）。
fn tmp_sibling(path: &Path) -> PathBuf {
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let tmp_name = format!(".{name}.tmp-{}-{n}", std::process::id());
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    }
}

/// 既存ファイルを置き換える。Windowsでは write-through 付きの
/// MoveFileExW を使い、旧ファイルを先に消す窓を作らない。
pub fn replace_file(from: &Path, to: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        const MOVEFILE_REPLACE_EXISTING: u32 = 0x0000_0001;
        const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;
        extern "system" {
            fn MoveFileExW(
                lp_existing_file_name: *const u16,
                lp_new_file_name: *const u16,
                dw_flags: u32,
            ) -> i32;
        }
        let wide = |p: &Path| -> Vec<u16> {
            p.as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        };
        let from_w = wide(from);
        let to_w = wide(to);
        let ok = unsafe {
            MoveFileExW(
                from_w.as_ptr(),
                to_w.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok == 0 {
            return Err(format!(
                "{}置換失敗: {}",
                to.display(),
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::fs::rename(from, to).map_err(|e| format!("{}置換失敗: {e}", to.display()))?;
        sync_parent_dir(to);
        Ok(())
    }
}

#[cfg(not(target_os = "windows"))]
fn sync_parent_dir(path: &Path) {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Ok(dir) = std::fs::File::open(parent) {
                let _ = dir.sync_all();
            }
        }
    }
}

/// ファイル内容をディスクへ書き切る（fsync）。
pub fn sync_file(path: &Path) -> Result<(), String> {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|e| format!("{}を開けません: {e}", path.display()))?;
    file.sync_all()
        .map_err(|e| format!("{}の同期に失敗: {e}", path.display()))
}

/// `bytes` を一時ファイルへ書いてfsyncし、`path` へ置き換える。
/// 途中で止まっても `path` は旧内容か新内容のどちらかで残る。
pub fn write_durable_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("{}のフォルダ作成失敗: {e}", path.display()))?;
        }
    }
    let tmp = tmp_sibling(path);
    let result = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| format!("{}書き込み失敗: {e}", path.display()))?;
        file.write_all(bytes)
            .map_err(|e| format!("{}書き込み失敗: {e}", path.display()))?;
        file.sync_all()
            .map_err(|e| format!("{}の同期に失敗: {e}", path.display()))?;
        drop(file);
        replace_file(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// バックアップ付き保存。
///
/// - 既存の正常な内容は `.bak2`（直前世代）へ退避してから本体を置き換える
/// - 本体置き換え後、新内容を `.bak`（最新ミラー）にも書く
/// - どの時点で止まっても、本体/.bak/.bak2 の少なくとも1つは正常に残る
///
/// `is_valid` は既存内容が正常かどうか（壊れた既存でバックアップを
/// 上書きしないため）。バックアップ書き込みの失敗は本体保存を止めない
/// （本体が正常に書ければ復旧可能性は残るため）が、エラーは返す前に
/// 本体保存を優先する。
pub fn write_with_backups(
    path: &Path,
    bytes: &[u8],
    is_valid: &dyn Fn(&[u8]) -> bool,
) -> Result<(), String> {
    let bak = backup_path(path);
    let bak2 = backup2_path(path);
    // 直前世代を .bak2 へ（既存が正常なときだけ。壊れた既存で
    // 正常なバックアップを潰さない）
    if let Ok(existing) = std::fs::read(path) {
        if is_valid(&existing) && existing != bytes {
            let _ = write_durable_atomic(&bak2, &existing);
        }
    }
    write_durable_atomic(path, bytes)?;
    // 最新ミラー。失敗しても本体は書けているので成功扱いにする。
    let _ = write_durable_atomic(&bak, bytes);
    Ok(())
}

/// `.bak` のパス（state.json → state.json.bak）。
pub fn backup_path(path: &Path) -> PathBuf {
    append_suffix(path, ".bak")
}

/// `.bak2` のパス（直前世代）。
pub fn backup2_path(path: &Path) -> PathBuf {
    append_suffix(path, ".bak2")
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// 壊れたファイルを `.corrupt-<日時>` へ退避する（上書きで消さない）。
/// 退避できたら退避先パスを返す。
pub fn quarantine_corrupt(path: &Path) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    for n in 0..100 {
        let suffix = if n == 0 {
            format!(".corrupt-{stamp}")
        } else {
            format!(".corrupt-{stamp}-{n}")
        };
        let dest = append_suffix(path, &suffix);
        if dest.exists() {
            continue;
        }
        if replace_file(path, &dest).is_ok() {
            return Some(dest);
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ycd-durable-{name}-{}-{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn durable_write_replaces_and_keeps_backups() {
        let dir = test_dir("write");
        let path = dir.join("state.json");
        let valid = |b: &[u8]| serde_json::from_slice::<serde_json::Value>(b).is_ok();
        write_with_backups(&path, br#"{"v":1}"#, &valid).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), br#"{"v":1}"#);
        // 初回保存でも .bak ミラーがある
        assert_eq!(std::fs::read(backup_path(&path)).unwrap(), br#"{"v":1}"#);
        write_with_backups(&path, br#"{"v":2}"#, &valid).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), br#"{"v":2}"#);
        assert_eq!(std::fs::read(backup_path(&path)).unwrap(), br#"{"v":2}"#);
        assert_eq!(std::fs::read(backup2_path(&path)).unwrap(), br#"{"v":1}"#);
        // 壊れた既存では .bak2 を潰さない
        std::fs::write(&path, vec![0u8; 64]).unwrap();
        write_with_backups(&path, br#"{"v":3}"#, &valid).unwrap();
        assert_eq!(std::fs::read(backup2_path(&path)).unwrap(), br#"{"v":1}"#);
        assert_eq!(std::fs::read(&path).unwrap(), br#"{"v":3}"#);
        // 一時ファイルが残っていない
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quarantine_moves_corrupt_file_aside() {
        let dir = test_dir("quarantine");
        let path = dir.join("state.json");
        std::fs::write(&path, vec![0u8; 128]).unwrap();
        let dest = quarantine_corrupt(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(std::fs::read(&dest).unwrap().len(), 128);
        assert!(dest
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains(".corrupt-"));
        // 無いファイルは退避しない
        assert!(quarantine_corrupt(&path).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
