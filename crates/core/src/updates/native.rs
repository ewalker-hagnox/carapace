//! Updates of the native binary: the release manifest (`latest.json`), the download checked
//! against the update key, and the replacement of the running executable. There is no path
//! that installs a package without a valid signature.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use super::minisign::{self, PublicKey};
use super::{
    InstallKind, Meter, Progress, UpdateError, UpdateInfo, install_kind, is_plain_version,
};

pub const ENDPOINT: &str =
    "https://github.com/tbounsiar/carapace/releases/latest/download/latest.json";
/// Packages are only downloaded from this repository's release assets.
const DOWNLOAD_PREFIX: &str = "https://github.com/tbounsiar/carapace/releases/download/";
/// Base64 of the minisign public key file. A release build can set its own key with
/// `CARAPACE_UPDATE_PUBKEY` at compile time.
pub const PUBLIC_KEY: &str = match option_env!("CARAPACE_UPDATE_PUBKEY") {
    Some(key) => key,
    None => {
        "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDlEOEMwQTkyRjQzOTQwM0QKUldROVFEbjBrZ3FNbmFKU20vVjFTSk5HSTJNTHVRR3FzTEQxSFFPM2IveGxwR0N6MkNqaHVXMWoK"
    }
};
const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_PACKAGE: u64 = 512 * 1024 * 1024;
const MAX_DATE_LEN: usize = 40;
const CHUNK: usize = 64 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// The update requests carry this user agent and nothing else about the app or the computer.
pub const USER_AGENT: &str = "Carapace";

/// What the manifest says about the update for this platform. The release notes and any other
/// field stay out: they are free text from the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub info: UpdateInfo,
    url: String,
    signature: String,
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    pub_date: Option<String>,
    platforms: HashMap<String, Asset>,
}

#[derive(Deserialize)]
struct Asset {
    signature: String,
    url: String,
}

/// `{os}-{arch}-native`, e.g. `windows-x86_64-native`: the key of the bare executable in the
/// manifest, apart from the installer packages of the same platform.
pub fn target() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    format!("{os}-{}-native", std::env::consts::ARCH)
}

/// The release asset built for `os` and `arch`, as named by the release workflow. Its signature
/// must carry `file:<this name>`.
fn asset_name(os: &str, arch: &str) -> Option<String> {
    let arch = match arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return None,
    };
    let ext = match os {
        "windows" => ".exe",
        "macos" | "linux" => "",
        _ => return None,
    };
    Some(format!("carapace-{os}-{arch}{ext}"))
}

fn newer(candidate: &str, current: &str) -> bool {
    match (
        semver::Version::parse(candidate),
        semver::Version::parse(current),
    ) {
        (Ok(c), Ok(cur)) => c > cur,
        _ => false,
    }
}

/// A date as the manifest writes it (RFC 3339); anything else is dropped.
fn sane_date(raw: Option<String>) -> Option<String> {
    raw.filter(|d| {
        !d.is_empty()
            && d.len() <= MAX_DATE_LEN
            && d.starts_with(|c: char| c.is_ascii_digit())
            && d.chars()
                .all(|c| c.is_ascii_digit() || "-:.TZ+ ".contains(c))
    })
}

/// `None` when the release is not newer than `current`.
pub fn parse_manifest(
    bytes: &[u8],
    current: &str,
    target: &str,
) -> Result<Option<Release>, UpdateError> {
    let manifest: Manifest = serde_json::from_slice(bytes).map_err(|_| UpdateError::Unavailable)?;
    let version = manifest.version.trim();
    let version = version.strip_prefix('v').unwrap_or(version);
    if !is_plain_version(version) {
        return Err(UpdateError::Unavailable);
    }
    if !newer(version, current) {
        return Ok(None);
    }
    let asset = manifest
        .platforms
        .get(target)
        .ok_or(UpdateError::Unavailable)?;
    if !asset.url.starts_with(DOWNLOAD_PREFIX)
        || asset.url.len() > 1024
        || asset
            .url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(UpdateError::Unavailable);
    }
    Ok(Some(Release {
        info: UpdateInfo {
            version: version.to_owned(),
            date: sane_date(manifest.pub_date),
        },
        url: asset.url.clone(),
        signature: asset.signature.clone(),
    }))
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .http_status_as_error(false)
        .max_redirects(5)
        .user_agent(USER_AGENT)
        .timeout_global(Some(timeout))
        .build()
        .into()
}

/// Reads the manifest. Blocking.
pub fn check(current: &str) -> Result<Option<Release>, UpdateError> {
    let mut response = agent(super::CHECK_TIMEOUT)
        .get(ENDPOINT)
        .call()
        .map_err(|_| UpdateError::Network)?;
    match response.status().as_u16() {
        200 => {}
        404 => return Err(UpdateError::Unavailable),
        _ => return Err(UpdateError::Network),
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_MANIFEST)
        .read_to_vec()
        .map_err(|_| UpdateError::Unavailable)?;
    parse_manifest(&bytes, current, &target())
}

/// Downloads the package and checks its signature with [`PUBLIC_KEY`]. `cancelled` is polled
/// between chunks. Blocking.
pub fn download(
    release: &Release,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Vec<u8>, UpdateError> {
    let mut response = agent(DOWNLOAD_TIMEOUT)
        .get(&release.url)
        .call()
        .map_err(|_| UpdateError::Network)?;
    if response.status().as_u16() != 200 {
        return Err(UpdateError::Network);
    }
    let total = response.body().content_length();
    if total.is_some_and(|t| t > MAX_PACKAGE) {
        return Err(UpdateError::Unavailable);
    }
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(MAX_PACKAGE)
        .reader();
    let mut bytes = Vec::with_capacity(total.unwrap_or(0) as usize);
    let mut chunk = vec![0; CHUNK];
    let mut meter = Meter::default();
    loop {
        if cancelled() {
            return Err(UpdateError::Cancelled);
        }
        let n = reader.read(&mut chunk).map_err(|_| UpdateError::Network)?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..n]);
        if let Some(p) = meter.add(n, total) {
            progress(p);
        }
    }
    verify(release, &bytes)?;
    Ok(bytes)
}

pub fn verify(release: &Release, bytes: &[u8]) -> Result<(), UpdateError> {
    let key = PublicKey::parse(PUBLIC_KEY).ok_or(UpdateError::Signature)?;
    let file =
        asset_name(std::env::consts::OS, std::env::consts::ARCH).ok_or(UpdateError::Signature)?;
    minisign::verify(
        &key,
        &release.signature,
        bytes,
        &release.info.version,
        &file,
    )
}

fn sibling(exe: &Path, suffix: &str) -> Option<PathBuf> {
    let name = exe.file_name()?.to_str()?;
    Some(exe.with_file_name(format!("{name}{suffix}")))
}

/// Whether the folder of `exe` takes new files: a package-managed install (`/usr/bin`,
/// `Program Files`) does not, and gets the release page instead.
fn writable_dir(exe: &Path) -> bool {
    let Some(probe) = sibling(exe, &format!(".probe-{}", std::process::id())) else {
        return false;
    };
    let created = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    if created {
        let _ = std::fs::remove_file(&probe);
    }
    created
}

/// In place on Windows and Linux when the executable's folder is writable; macOS app bundles
/// and debug builds are updated from the release page.
pub fn kind_here() -> InstallKind {
    let replaceable = cfg!(any(windows, target_os = "linux"))
        && std::env::current_exe().is_ok_and(|exe| writable_dir(&exe));
    install_kind(replaceable, cfg!(debug_assertions))
}

/// Writes `bytes` next to `exe`, then swaps it in. Windows lets a running executable be
/// renamed but not replaced, so the old one moves aside first and comes back on failure.
pub fn replace_exe(exe: &Path, bytes: &[u8]) -> Result<(), UpdateError> {
    let failed = |_| UpdateError::InstallFailed;
    let new = sibling(exe, ".new").ok_or(UpdateError::InstallFailed)?;
    let old = sibling(exe, ".old").ok_or(UpdateError::InstallFailed)?;
    let _ = std::fs::remove_file(&new);
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o755);
        }
        let mut file = options.open(&new).map_err(failed)?;
        std::io::Write::write_all(&mut file, bytes).map_err(failed)?;
        file.sync_all().map_err(failed)?;
    }
    let mut restored = true;
    let swapped = if cfg!(windows) {
        let _ = std::fs::remove_file(&old);
        std::fs::rename(exe, &old).and_then(|()| {
            std::fs::rename(&new, exe).inspect_err(|_| {
                restored = std::fs::rename(&old, exe).is_ok();
            })
        })
    } else {
        std::fs::rename(&new, exe)
    };
    if swapped.is_err() {
        // With nothing back at `exe`, `.new` and `.old` are the only copies left: keep both.
        if restored {
            let _ = std::fs::remove_file(&new);
        }
        return Err(UpdateError::InstallFailed);
    }
    Ok(())
}

/// Installs a downloaded package over the running executable and returns its path.
pub fn install(release: &Release, bytes: &[u8]) -> Result<PathBuf, UpdateError> {
    verify(release, bytes)?;
    let exe = std::env::current_exe().map_err(|_| UpdateError::InstallFailed)?;
    replace_exe(&exe, bytes)?;
    Ok(exe)
}

fn relaunch_command(exe: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(exe);
    // The instance lock may still be held, by this process or the one exiting: the new one waits.
    command.arg(crate::instance::AFTER_UPDATE_ARG);
    command
}

/// Starts the installed executable; the caller then quits.
pub fn relaunch(exe: &Path) -> Result<(), UpdateError> {
    relaunch_command(exe)
        .spawn()
        .map(|_| ())
        .map_err(|_| UpdateError::RestartRequired)
}

/// Removes what an earlier update left beside the executable.
pub fn clean_up() {
    if let Ok(exe) = std::env::current_exe() {
        if !exe.exists() {
            return;
        }
        for suffix in [".old", ".new"] {
            if let Some(path) = sibling(&exe, suffix) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_relaunch_after_an_update_says_so() {
        let command = super::relaunch_command(std::path::Path::new("carapace"));
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [crate::instance::AFTER_UPDATE_ARG]
        );
    }

    #[test]
    fn asset_names_match_the_release_workflow() {
        let cases = [
            ("windows", "x86_64", Some("carapace-windows-x64.exe")),
            ("windows", "aarch64", Some("carapace-windows-arm64.exe")),
            ("macos", "aarch64", Some("carapace-macos-arm64")),
            ("macos", "x86_64", Some("carapace-macos-x64")),
            ("linux", "x86_64", Some("carapace-linux-x64")),
            ("linux", "aarch64", Some("carapace-linux-arm64")),
            ("linux", "riscv64", None),
            ("freebsd", "x86_64", None),
        ];
        for (os, arch, name) in cases {
            assert_eq!(asset_name(os, arch).as_deref(), name, "{os} {arch}");
        }
    }

    use super::*;

    fn manifest(version: &str, url: &str) -> Vec<u8> {
        serde_json::json!({
            "version": version,
            "notes": "anything <b>here</b>",
            "pub_date": "2026-12-01T10:00:00Z",
            "platforms": {
                "windows-x86_64-native": {"signature": "c2ln", "url": url},
            }
        })
        .to_string()
        .into_bytes()
    }

    const URL: &str = "https://github.com/tbounsiar/carapace/releases/download/v1.0.0/carapace.exe";

    #[test]
    fn a_newer_release_for_this_target_is_found() {
        let r = parse_manifest(&manifest("v1.0.0", URL), "0.3.0", "windows-x86_64-native")
            .unwrap()
            .unwrap();
        assert_eq!(
            r.info,
            UpdateInfo {
                version: "1.0.0".into(),
                date: Some("2026-12-01T10:00:00Z".into())
            }
        );
        assert_eq!(r.url, URL);
    }

    #[test]
    fn same_or_older_versions_are_not_updates() {
        for v in ["0.3.0", "0.2.9", "0.3.0-rc.1"] {
            assert_eq!(
                parse_manifest(&manifest(v, URL), "0.3.0", "windows-x86_64-native"),
                Ok(None),
                "{v}"
            );
        }
    }

    #[test]
    fn bad_manifests_are_unavailable() {
        let t = "windows-x86_64-native";
        let bad = [
            parse_manifest(b"{", "0.3.0", t),
            parse_manifest(&manifest("1.0", URL), "0.3.0", t),
            parse_manifest(&manifest("1.0.0+build", URL), "0.3.0", t),
            parse_manifest(&manifest("1.0.0", URL), "0.3.0", "linux-x86_64-native"),
            parse_manifest(&manifest("1.0.0", "http://github.com/x"), "0.3.0", t),
            parse_manifest(
                &manifest("1.0.0", "https://example.com/carapace.exe"),
                "0.3.0",
                t,
            ),
        ];
        for result in bad {
            assert_eq!(result, Err(UpdateError::Unavailable));
        }
    }

    #[test]
    fn odd_dates_are_dropped() {
        assert_eq!(sane_date(Some("<script>".into())), None);
        assert_eq!(sane_date(Some(String::new())), None);
        assert_eq!(
            sane_date(Some("2026-01-02 03:04:05.6 +00:00".into())).as_deref(),
            Some("2026-01-02 03:04:05.6 +00:00")
        );
    }

    #[test]
    fn the_target_names_os_arch_and_native() {
        let t = target();
        assert!(t.ends_with("-native"), "{t}");
        assert!(!t.starts_with("macos"), "{t}");
    }

    #[test]
    fn a_signature_from_another_key_is_refused_before_install() {
        let k = super::super::minisign::testing::signing(3);
        let r = Release {
            info: UpdateInfo {
                version: "1.0.0".into(),
                date: None,
            },
            url: URL.into(),
            signature: super::super::minisign::testing::sign_b64(&k, b"bin", "version:1.0.0"),
        };
        assert_eq!(verify(&r, b"bin"), Err(UpdateError::Signature));
        assert_eq!(install(&r, b"bin"), Err(UpdateError::Signature));
    }

    #[test]
    fn the_executable_is_replaced_and_leftovers_cleaned() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("carapace-gpui.exe");
        std::fs::write(&exe, b"old").unwrap();
        replace_exe(&exe, b"new").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert!(!dir.path().join("carapace-gpui.exe.new").exists());
        replace_exe(&exe, b"newer").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"newer");
        assert!(writable_dir(&exe));
        assert!(std::fs::read_dir(dir.path()).unwrap().count() <= 2);
    }

    #[test]
    fn a_missing_folder_fails_the_install() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("gone").join("carapace");
        assert_eq!(replace_exe(&exe, b"x"), Err(UpdateError::InstallFailed));
        assert!(!writable_dir(&exe));
    }
}
