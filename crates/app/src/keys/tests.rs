use std::time::Duration;

use carapace_core::key_edit::{GenerateRequest, KeyView};
use carapace_core::keys::KeyType;
use gpui_kit::{TestAppContext, VisualTestContext};

use super::*;
use crate::backend::Backend;

fn wait(cx: &mut VisualTestContext, done: impl Fn(&mut VisualTestContext) -> bool) {
    for _ in 0..1000 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out");
}

#[gpui_kit::test]
fn the_page_lists_keys_and_deletes_their_files(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let (backend, _) = Backend::for_tests(dir.path().to_path_buf());
    let (store, secrets) = (backend.store.clone(), backend.secrets.clone());
    let generated = backend.spawn(async move {
        key_edit::generate(
            &store,
            &secrets,
            None,
            GenerateRequest {
                name: "Deploy".into(),
                file_name: "deploy".into(),
                dir: None,
                algorithm: KeyType::Ed25519,
                comment: "ci".into(),
                passphrase: None,
                remember_passphrase: false,
            },
        )
        .await
    });
    let key: KeyView = futures::executor::block_on(generated).unwrap().unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(backend);
        crate::model::init(cx);
    });
    let (page, cx) = cx.add_window_view(|_, cx| KeysPage::new(cx));
    let keys = page.read_with(cx, |p, _| p.store.clone());
    wait(cx, |cx| keys.read_with(cx, |s, _| s.loaded));
    keys.read_with(cx, |s, _| {
        assert_eq!(s.names(), vec!["Deploy".to_owned()]);
        assert_eq!(type_label(&s.keys[0]), "Ed25519");
    });

    let path = key.key.path.clone();
    cx.update(|_, cx| {
        let b = cx.backend();
        let (store, secrets, id) = (b.store.clone(), b.secrets.clone(), key.key.id.clone());
        call(
            async move { key_edit::delete(&store, &secrets, &id, true) },
            |result, _| result.unwrap(),
            cx,
        );
    });
    wait(cx, |cx| keys.read_with(cx, |s, _| s.keys.is_empty()));
    assert!(!std::path::Path::new(&path).exists());
}
