use pc_core::testing::fixture_root;

#[test]
fn invalid_masks_and_background_arguments_do_not_start_models() {
    let t = fixture_root();
    let mask = t.path().join("empty.png");
    image::GrayImage::new(64, 48).save(&mask).unwrap();
    let mut command = assert_cmd::Command::cargo_bin("photo-codex").unwrap();
    command
        .arg("--root")
        .arg(t.path())
        .args(["erase", "a1b2c3d4e5f6", "--mask"])
        .arg(mask)
        .assert()
        .code(1);
    let mut command = assert_cmd::Command::cargo_bin("photo-codex").unwrap();
    command
        .arg("--root")
        .arg(t.path())
        .args([
            "background",
            "a1b2c3d4e5f6",
            "--mode",
            "color",
            "--color",
            "#GG0000",
        ])
        .assert()
        .code(1);
    assert!(!t.path().join("models").exists());
    assert_eq!(
        pc_core::store::Root::new(t.path())
            .load_meta("a1b2c3d4e5f6")
            .unwrap()
            .current,
        3
    );
}
