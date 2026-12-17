//! Steam screenshot discovery under `userdata/*/760/remote/<appid>/screenshots/` for the Stereo
//! Comfort X-Ray analyzer.
//!
//! # Architectural Role
//! Steam stores local screenshots under `<steam_root>/userdata/<account_id>/760/remote/<appid>/screenshots/`
//! with scaled previews inside a sibling `thumbnails/` subdirectory. [`default_steam_root`] locates
//! the active Steam root on Linux/SteamOS (`~/.local/share/Steam` with `~/.steam/steam` fallback),
//! and [`find_latest_screenshot`] finds the newest supported uncompressed/lossless capture
//! (`.png`, `.bmp`, `.ppm`, case-insensitive) either for a specific Steam `appid` or across all
//! numeric app directories.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Primary Steam root relative to `$HOME` on Linux/SteamOS.
const PRIMARY_STEAM_REL: &str = ".local/share/Steam";

/// Legacy symlink/fallback Steam root relative to `$HOME`.
const FALLBACK_STEAM_REL: &str = ".steam/steam";

/// Resolves the default Steam root directory under `home`.
///
/// Checks `<home>/.local/share/Steam` first, then `<home>/.steam/steam`, and falls back to
/// `<home>/.local/share/Steam` when neither directory exists yet.
pub fn default_steam_root(home: &Path) -> PathBuf {
    let primary = home.join(PRIMARY_STEAM_REL);
    if primary.is_dir() {
        return primary;
    }
    let fallback = home.join(FALLBACK_STEAM_REL);
    if fallback.is_dir() {
        return fallback;
    }
    primary
}

/// Finds the newest supported screenshot (`.png`, `.bmp`, or `.ppm`, case-insensitive) under
/// `<steam_root>/userdata/*/760/remote/<appid>/screenshots/`.
///
/// - When `appid` is `Some(id)`, only that application's `screenshots/` directory is scanned.
/// - When `appid` is `None`, every numeric `<appid>` directory under `760/remote/` across all
///   Steam user profiles is scanned.
/// - `thumbnails/` and all other subdirectories are skipped (non-recursive).
/// - Returns the file with the newest modification time (`mtime`), breaking identical-`mtime` ties
///   deterministically by lexicographically greater path.
/// - Returns `None` cleanly if `steam_root`, `userdata/`, or matching screenshot directories are
///   missing or contain no supported files.
pub fn find_latest_screenshot(steam_root: &Path, appid: Option<u32>) -> Option<PathBuf> {
    let userdata = steam_root.join("userdata");
    let user_entries = fs::read_dir(userdata).ok()?;

    let mut best: Option<(SystemTime, PathBuf)> = None;

    for user_entry in user_entries.flatten() {
        let user_path = user_entry.path();
        if !user_path.is_dir() {
            continue;
        }
        let remote_dir = user_path.join("760").join("remote");
        if !remote_dir.is_dir() {
            continue;
        }

        if let Some(id) = appid {
            scan_screenshots_dir(
                &remote_dir.join(id.to_string()).join("screenshots"),
                &mut best,
            );
        } else {
            let Ok(app_entries) = fs::read_dir(&remote_dir) else {
                continue;
            };
            for app_entry in app_entries.flatten() {
                let is_numeric = app_entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| !name.is_empty() && name.parse::<u32>().is_ok());
                if !is_numeric {
                    continue;
                }
                let app_path = app_entry.path();
                if !app_path.is_dir() {
                    continue;
                }
                scan_screenshots_dir(&app_path.join("screenshots"), &mut best);
            }
        }
    }

    best.map(|(_, path)| path)
}

fn scan_screenshots_dir(dir: &Path, best: &mut Option<(SystemTime, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || !is_supported_screenshot(&path) {
            continue;
        }
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let replace = match best {
            None => true,
            Some((best_mtime, best_path)) => {
                mtime > *best_mtime || (mtime == *best_mtime && path > *best_path)
            }
        };
        if replace {
            *best = Some((mtime, path));
        }
    }
}

fn is_supported_screenshot(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("png")
                || ext.eq_ignore_ascii_case("bmp")
                || ext.eq_ignore_ascii_case("ppm")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::time::Duration;

    fn fresh_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "flat3d-steam-screenshots-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn write_with_mtime(path: &Path, secs: u64) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dir");
        }
        let file = File::create(path).expect("create screenshot file");
        let ts = SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        file.set_modified(ts).expect("set file mtime");
    }

    #[test]
    fn default_steam_root_prefers_primary_then_fallback_then_default() {
        let home = fresh_dir("roots");

        // Neither exists -> defaults to .local/share/Steam.
        assert_eq!(default_steam_root(&home), home.join(".local/share/Steam"));

        // Only fallback exists -> returns .steam/steam.
        let fallback = home.join(".steam/steam");
        fs::create_dir_all(&fallback).expect("create fallback");
        assert_eq!(default_steam_root(&home), fallback);

        // Primary also exists -> prefers .local/share/Steam.
        let primary = home.join(".local/share/Steam");
        fs::create_dir_all(&primary).expect("create primary");
        assert_eq!(default_steam_root(&home), primary);

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn find_latest_screenshot_handles_missing_dirs() {
        let root = fresh_dir("missing");
        let nonexistent = root.join("does-not-exist");
        assert_eq!(find_latest_screenshot(&nonexistent, None), None);
        assert_eq!(find_latest_screenshot(&nonexistent, Some(2651280)), None);

        // Empty userdata dir also yields None cleanly.
        fs::create_dir_all(root.join("userdata/12345/760/remote/2651280/screenshots"))
            .expect("create empty screenshots dir");
        assert_eq!(find_latest_screenshot(&root, None), None);
        assert_eq!(find_latest_screenshot(&root, Some(2651280)), None);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_latest_screenshot_filters_appid_and_extensions() {
        let root = fresh_dir("appid-ext");
        let app_dir = root.join("userdata/1001/760/remote/2651280/screenshots");
        let other_dir = root.join("userdata/1001/760/remote/502500/screenshots");

        let png = app_dir.join("shot_01.png");
        let bmp = app_dir.join("shot_02.BMP");
        let ppm = app_dir.join("shot_03.PpM");
        let jpg = app_dir.join("shot_04.jpg");
        let other_newer = other_dir.join("other_05.png");

        write_with_mtime(&png, 1_700_000_010);
        write_with_mtime(&bmp, 1_700_000_020);
        write_with_mtime(&ppm, 1_700_000_030);
        write_with_mtime(&jpg, 1_700_000_099);
        write_with_mtime(&other_newer, 1_700_000_200);

        assert_eq!(find_latest_screenshot(&root, Some(2651280)), Some(ppm));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_latest_screenshot_scans_all_numeric_appids_when_none() {
        let root = fresh_dir("all-numeric");
        let sm2 = root.join("userdata/1001/760/remote/2651280/screenshots/a.png");
        let ac7 = root.join("userdata/2002/760/remote/502500/screenshots/b.PNG");
        let non_numeric = root.join("userdata/2002/760/remote/non_numeric/screenshots/c.png");

        write_with_mtime(&sm2, 1_700_000_100);
        write_with_mtime(&ac7, 1_700_000_200);
        write_with_mtime(&non_numeric, 1_700_000_999);

        assert_eq!(find_latest_screenshot(&root, None), Some(ac7));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_latest_screenshot_skips_thumbnails_and_subdirs() {
        let root = fresh_dir("skip-thumbs");
        let shots = root.join("userdata/1001/760/remote/870780/screenshots");
        let real_shot = shots.join("main.bmp");
        let thumb_shot = shots.join("thumbnails/main.png");
        let nested_shot = shots.join("nested/newer.ppm");

        write_with_mtime(&real_shot, 1_700_000_050);
        write_with_mtime(&thumb_shot, 1_700_000_500);
        write_with_mtime(&nested_shot, 1_700_000_600);

        assert_eq!(find_latest_screenshot(&root, Some(870780)), Some(real_shot));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_latest_screenshot_breaks_mtime_ties_lexicographically() {
        let root = fresh_dir("tie-break");
        let shots = root.join("userdata/1001/760/remote/3280350/screenshots");
        let first = shots.join("20261217060000_1.png");
        let second = shots.join("20261217060000_2.png");

        write_with_mtime(&first, 1_700_000_500);
        write_with_mtime(&second, 1_700_000_500);

        assert_eq!(find_latest_screenshot(&root, Some(3280350)), Some(second));

        let _ = fs::remove_dir_all(&root);
    }
}
