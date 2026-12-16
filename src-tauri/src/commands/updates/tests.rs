use tauri_plugin_updater::Error as PluginError;

use super::*;
use crate::updates::InstallKind;

fn store() -> (tempfile::TempDir, ConfigStore) {
    let dir = tempfile::tempdir().unwrap();
    let s = ConfigStore::new(dir.path().to_path_buf());
    (dir, s)
}

#[test]
fn skip_validates_the_version_and_stores_it() {
    let (d, s) = store();
    let u = AppUpdates::new("0.2.0", InstallKind::InPlace);
    for bad in ["", "v0.3.0", "0.3.0+x", "../0.3.0", "0.3"] {
        let e = skip_in(&s, &u, bad).unwrap_err();
        assert_eq!(e.code, "invalid_input");
        assert_eq!(e.key, Some("errors.updates.invalidVersion"));
        assert!(!e.message.contains(bad) || bad.is_empty());
    }
    assert!(!d.path().join("settings.toml").exists());
    let state = skip_in(&s, &u, "0.3.0").unwrap();
    assert_eq!(state.skipped_version.as_deref(), Some("0.3.0"));
    assert!(state.auto_check);
    let text = std::fs::read_to_string(d.path().join("settings.toml")).unwrap();
    assert_eq!(text, "[updates]\nskipped_version = \"0.3.0\"\n");
    assert_eq!(prefs(&s).skipped.as_deref(), Some("0.3.0"));
}

#[test]
fn auto_check_follows_the_stored_value() {
    let (_d, s) = store();
    assert!(prefs(&s).auto_check);
    s.set_update_auto_check(false).unwrap();
    assert!(!prefs(&s).auto_check);
    s.set_update_auto_check(true).unwrap();
    assert!(prefs(&s).auto_check);
}

#[test]
fn a_settings_file_that_cannot_be_read_stops_the_automatic_check() {
    let (d, s) = store();
    std::fs::write(d.path().join("settings.toml"), "[updates").unwrap();
    assert_eq!(
        prefs(&s),
        Prefs {
            auto_check: false,
            skipped: None
        }
    );
}

#[test]
fn update_errors_map_to_command_errors() {
    let e = CommandError::from(UpdateError::Signature);
    let json = serde_json::to_value(&e).unwrap();
    assert_eq!(json["code"], "signature_invalid");
    assert_eq!(json["key"], "errors.updates.signature");
    assert!(json.get("params").is_none());
    assert_eq!(
        CommandError::from(UpdateError::NotUploaded).code,
        "not_uploaded"
    );
    assert_eq!(CommandError::from(UpdateError::Busy).code, "busy");
}

#[test]
fn plugin_errors_are_classified_without_their_text() {
    let mismatch = || PluginError::SignedVersionMismatch {
        signed: "0.1.0".into(),
        announced: "9.0.0".into(),
    };
    for stage in [Stage::Check, Stage::Download, Stage::Install] {
        assert_eq!(classify(&mismatch(), stage), UpdateError::Signature);
        assert_eq!(
            classify(&PluginError::MissingSignedVersion, stage),
            UpdateError::Signature
        );
        assert_eq!(
            classify(&PluginError::SignatureUtf8("x".into()), stage),
            UpdateError::Signature
        );
    }
    let io = || PluginError::Io(std::io::Error::other("/secret/path"));
    assert_eq!(classify(&io(), Stage::Check), UpdateError::Network);
    assert_eq!(classify(&io(), Stage::Download), UpdateError::Network);
    assert_eq!(classify(&io(), Stage::Install), UpdateError::InstallFailed);
    for e in [
        PluginError::ReleaseNotFound,
        PluginError::TargetsNotFound(vec!["windows-x86_64".into()]),
        PluginError::Network("Download request failed with status: 404".into()),
        PluginError::InsecureTransportProtocol,
    ] {
        assert_eq!(classify(&e, Stage::Check), UpdateError::Unavailable);
    }
    assert_eq!(
        classify(&PluginError::PackageInstallFailed, Stage::Install),
        UpdateError::InstallFailed
    );
}

#[test]
fn self_replacing_follows_the_bundle() {
    use BundleType as B;
    for b in [B::Nsis, B::Msi, B::App, B::AppImage] {
        assert!(self_replacing(Some(b)));
    }
    for b in [Some(B::Deb), Some(B::Rpm), Some(B::Dmg), None] {
        assert!(!self_replacing(b));
    }
}
