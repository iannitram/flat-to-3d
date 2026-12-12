//! Host install and uninstall plans (no daemon, no root).

const FIX_PLAN: &str = "build the plan with install::install_plan(home, src_dir)";
const FIX_MISSING_BINARY: &str =
    "run flat3d-inject install from the release folder that holds flat3d-inject and flat3d-run";
const FIX_UNINSTALL: &str = "remove that file by hand, then re-run flat3d-inject uninstall";
const IO_INSTALL: &str = "make that folder writable, then re-run flat3d-inject install";

pub fn bin_dir(home: &str) -> String {
    format!("{home}/.local/bin")
}

#[derive(Debug, Clone)]
pub struct InstallPlan {
    pub copies: Vec<(String, String)>,
    pub home: String,
    pub dirs: Vec<String>,
    pub trees: Vec<(String, String)>,
    pub manifest: String,
}

pub fn install_plan(home: &str, src_dir: &str) -> InstallPlan {
    let bin_dir = bin_dir(home);
    let copies = vec![
        (
            format!("{src_dir}/flat3d-inject"),
            format!("{bin_dir}/flat3d-inject"),
        ),
        (
            format!("{src_dir}/flat3d-run"),
            format!("{bin_dir}/flat3d-run"),
        ),
    ];
    InstallPlan {
        copies,
        home: home.to_string(),
        dirs: vec![
            bin_dir,
            format!("{home}/.local/share/flat3d/recipes"),
            format!("{home}/.local/share/flat3d/systems"),
        ],
        trees: vec![
            (
                format!("{src_dir}/recipes"),
                format!("{home}/.local/share/flat3d/recipes"),
            ),
            (
                format!("{src_dir}/systems"),
                format!("{home}/.local/share/flat3d/systems"),
            ),
        ],
        manifest: format!("{home}/.local/share/flat3d/installed.txt"),
    }
}

#[derive(Debug, Clone)]
pub struct UninstallPlan {
    pub removes: Vec<String>,
    pub home: String,
    pub manifest: String,
    pub launch_records: String,
}

pub fn uninstall_plan(home: &str) -> UninstallPlan {
    let bin_dir = bin_dir(home);
    UninstallPlan {
        removes: vec![
            format!("{bin_dir}/flat3d-inject"),
            format!("{bin_dir}/flat3d-run"),
        ],
        home: home.to_string(),
        manifest: format!("{home}/.local/share/flat3d/installed.txt"),
        launch_records: format!("{home}/.local/share/flat3d/launch-options"),
    }
}

pub fn execute(
    plan: &InstallPlan,
    _r: &mut dyn crate::exec::CommandRunner,
) -> Result<crate::api::InstallReport, crate::api::ApiError> {
    use std::{fs, path::Path};
    let roots = install_roots(&plan.home);
    let destinations = plan
        .copies
        .iter()
        .map(|(_, d)| d)
        .chain(plan.trees.iter().map(|(_, d)| d))
        .chain(std::iter::once(&plan.manifest));
    for path in destinations {
        if !inside_roots(path, &roots) {
            return Err(crate::api::ApiError::new(
                "refused",
                &format!("{path} is outside the install folders; fix: {FIX_PLAN}"),
            ));
        }
    }
    for path in &plan.dirs {
        let probe = if path.ends_with('/') {
            path.clone()
        } else {
            format!("{path}/")
        };
        if !inside_roots(&probe, &roots) {
            return Err(crate::api::ApiError::new(
                "refused",
                &format!("{path} is outside the install folders; fix: {FIX_PLAN}"),
            ));
        }
    }
    for (src, _) in &plan.copies {
        if !Path::new(src).is_file() {
            return Err(crate::api::ApiError::new(
                "io",
                &format!("missing {src}; fix: {FIX_MISSING_BINARY}"),
            ));
        }
    }
    let mut written = Vec::new();
    let operation: Result<(), crate::api::ApiError> = (|| {
        for dir in &plan.dirs {
            fs::create_dir_all(dir).map_err(|e| io_error(dir, &e, IO_INSTALL))?;
        }
        for (src, dst) in &plan.copies {
            copy_chmod(src, dst, 0o755)?;
            written.push(dst.clone());
        }
        for (src, dst) in &plan.trees {
            if !Path::new(src).is_dir() {
                continue;
            }
            let data_extension = if Path::new(src).ends_with("recipes") {
                Some("recipe")
            } else if Path::new(src).ends_with("systems") {
                Some("system")
            } else {
                None
            };
            fs::create_dir_all(dst).map_err(|e| io_error(dst, &e, IO_INSTALL))?;
            let entries = fs::read_dir(src).map_err(|e| io_error(src, &e, IO_INSTALL))?;
            for entry in entries {
                let entry = entry.map_err(|e| io_error(src, &e, IO_INSTALL))?;
                if !entry
                    .file_type()
                    .map_err(|e| io_error(&entry.path().display().to_string(), &e, IO_INSTALL))?
                    .is_file()
                {
                    continue;
                }
                if data_extension.is_some_and(|extension| {
                    entry.path().extension().is_none_or(|e| e != extension)
                }) {
                    continue;
                }
                let dest = format!("{dst}/{}", entry.file_name().to_string_lossy());
                let mode = if data_extension.is_some() {
                    0o644
                } else {
                    0o755
                };
                copy_chmod(&entry.path().display().to_string(), &dest, mode)?;
                written.push(dest);
            }
        }
        Ok(())
    })();
    if let Err(error) = operation {
        if !written.is_empty() {
            let _ = write_manifest(&plan.manifest, &written);
        }
        return Err(error);
    }
    write_manifest(&plan.manifest, &written)?;
    written.push(plan.manifest.clone());
    Ok(crate::api::InstallReport {
        written,
        ran: Vec::new(),
        summary: String::new(),
    })
}

pub fn execute_uninstall(
    plan: &UninstallPlan,
    _r: &mut dyn crate::exec::CommandRunner,
) -> Result<crate::api::InstallReport, crate::api::ApiError> {
    use std::{fs, io::ErrorKind};
    let roots = install_roots(&plan.home);
    let mut written = Vec::new();
    let mut notes = Vec::new();
    remove_recorded_launch_options(plan)?;
    let mut paths = plan.removes.clone();
    if let Ok(contents) = fs::read_to_string(&plan.manifest) {
        paths.extend(contents.lines().map(str::to_string));
    }
    paths.push(plan.manifest.clone());
    for path in paths {
        if !inside_roots(&path, &roots) {
            notes.push(format!("refused {path}"));
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => written.push(path),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                return Err(crate::api::ApiError::new(
                    "io",
                    &format!("{path}: {e}; fix: {FIX_UNINSTALL}"),
                ));
            }
        }
    }
    for dir in created_dirs(&plan.home) {
        let _ = fs::remove_dir(&dir);
    }
    Ok(crate::api::InstallReport {
        written,
        ran: Vec::new(),
        summary: notes.join("; "),
    })
}

fn remove_recorded_launch_options(plan: &UninstallPlan) -> Result<(), crate::api::ApiError> {
    use std::{fs, io::ErrorKind, path::Path};
    let records = Path::new(&plan.launch_records);
    let entries = match fs::read_dir(records) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error(&plan.launch_records, &error, FIX_UNINSTALL)),
    };
    let steam = Path::new(&plan.home).join(crate::steam::DEFAULT_STEAM_ROOT);
    let userdata = match fs::read_dir(steam.join("userdata")) {
        Ok(entries) => entries.filter_map(Result::ok).collect::<Vec<_>>(),
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            return Err(io_error(
                &steam.display().to_string(),
                &error,
                FIX_UNINSTALL,
            ));
        }
    };
    for entry in entries {
        let entry = entry.map_err(|error| io_error(&plan.launch_records, &error, FIX_UNINSTALL))?;
        let Some(appid) = entry
            .path()
            .file_stem()
            .and_then(|value| value.to_str())
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        let text = match fs::read_to_string(entry.path()) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("warning: keeping unreadable launch-options record for {appid}: {error}");
                continue;
            }
        };
        let record: crate::launch_options::LaunchRecord = match serde_json::from_str::<
            crate::launch_options::LaunchRecord,
        >(&text)
        {
            Ok(record) if record.version == crate::launch_options::LAUNCH_RECORD_VERSION => record,
            Ok(record) => {
                eprintln!(
                    "warning: keeping launch-options record for {appid}: unsupported version {}",
                    record.version
                );
                continue;
            }
            Err(error) => {
                eprintln!("warning: keeping corrupt launch-options record for {appid}: {error}");
                continue;
            }
        };
        let mut all_done = true;
        for user in &userdata {
            let config = user.path().join("config/localconfig.vdf");
            let current = match fs::read_to_string(&config) {
                Ok(text) => text,
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => {
                    eprintln!("warning: could not read {}: {error}", config.display());
                    all_done = false;
                    continue;
                }
            };
            match crate::steam::remove_recorded_wrapper(&current, appid, &record) {
                Ok(Some(updated)) => {
                    if let Err(error) = crate::fsx::write_atomic(&config, updated.as_bytes()) {
                        eprintln!("warning: could not write {}: {error}", config.display());
                        all_done = false;
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    eprintln!("warning: could not restore {}: {error}", config.display());
                    all_done = false;
                }
            }
        }
        if all_done {
            fs::remove_file(entry.path()).map_err(|error| {
                io_error(&entry.path().display().to_string(), &error, FIX_UNINSTALL)
            })?;
        }
    }
    let _ = fs::remove_dir(records);
    Ok(())
}

fn io_error(path: &str, error: &std::io::Error, fix: &str) -> crate::api::ApiError {
    crate::api::ApiError::new("io", &format!("{path}: {error}; fix: {fix}"))
}

fn install_roots(home: &str) -> Vec<String> {
    vec![
        format!("{home}/.local/bin/"),
        format!("{home}/.local/share/flat3d/"),
    ]
}

fn created_dirs(home: &str) -> Vec<String> {
    [
        ".local/share/flat3d/recipes",
        ".local/share/flat3d/systems",
        ".local/share/flat3d",
        ".local/share",
        ".local/bin",
        ".local",
    ]
    .into_iter()
    .map(|entry| format!("{home}/{entry}"))
    .collect()
}

fn inside_roots(path: &str, roots: &[String]) -> bool {
    !std::path::Path::new(path)
        .components()
        .any(|c| c == std::path::Component::ParentDir)
        && roots.iter().any(|root| path.starts_with(root))
}

fn write_manifest(path: &str, files: &[String]) -> Result<(), crate::api::ApiError> {
    let mut all: Vec<String> = Vec::new();
    if let Ok(existing) = std::fs::read_to_string(path) {
        all.extend(
            existing
                .lines()
                .filter(|l| !l.is_empty())
                .map(str::to_string),
        );
    }
    for file in files {
        if !all.contains(file) {
            all.push(file.clone());
        }
    }
    let body = if all.is_empty() {
        String::new()
    } else {
        format!("{}\n", all.join("\n"))
    };
    std::fs::write(path, body).map_err(|e| io_error(path, &e, IO_INSTALL))
}

fn copy_chmod(src: &str, dst: &str, mode: u32) -> Result<(), crate::api::ApiError> {
    place(dst, mode, |tmp| std::fs::copy(src, tmp).map(|_| ()))
}

fn place(
    dst: &str,
    mode: u32,
    fill: impl FnOnce(&str) -> std::io::Result<()>,
) -> Result<(), crate::api::ApiError> {
    let tmp = format!("{dst}.tmp");
    let result = (|| {
        fill(&tmp).map_err(|e| io_error(dst, &e, IO_INSTALL))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))
                .map_err(|e| io_error(dst, &e, IO_INSTALL))?;
        }
        let _ = mode;
        std::fs::rename(&tmp, dst).map_err(|e| io_error(dst, &e, IO_INSTALL))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}
