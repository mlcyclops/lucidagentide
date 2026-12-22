//! Characterization: `chat_bg.ts` has no TS tests. All cases use a temp dir via the *_in variants.
mod common;
use common::TempDir;
use lucid_session::chat_bg::*;

fn patch(image: Option<&str>, mode: Option<&str>, opacity: Option<f64>) -> ChatBgPatch {
    ChatBgPatch {
        image: image.map(Into::into),
        mode: mode.map(Into::into),
        opacity,
    }
}
fn default_bg() -> ChatBg {
    ChatBg {
        image: String::new(),
        mode: ChatBgMode::Off,
        opacity: 0.25,
    }
}

#[test]
fn missing_or_corrupt_file_loads_the_default() {
    let d = TempDir::new("bg");
    assert_eq!(load_chat_bg_in(d.path()), default_bg());
    std::fs::write(d.path().join("lucid-chatbg.json"), "{torn").unwrap();
    assert_eq!(load_chat_bg_in(d.path()), default_bg());
}

#[test]
fn save_then_load_round_trips_and_writes_the_documented_shape() {
    let d = TempDir::new("bg");
    let r = save_chat_bg_in(
        d.path(),
        &patch(
            Some("data:image/png;base64,AAA"),
            Some("ambient"),
            Some(0.5),
        ),
    );
    assert!(r.ok);
    assert_eq!(r.error, None);
    let want = ChatBg {
        image: "data:image/png;base64,AAA".into(),
        mode: ChatBgMode::Ambient,
        opacity: 0.5,
    };
    assert_eq!(r.data, Some(want.clone()));
    assert_eq!(load_chat_bg_in(d.path()), want);
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(d.path().join("lucid-chatbg.json")).unwrap())
            .unwrap();
    assert_eq!(
        v,
        serde_json::json!({"image":"data:image/png;base64,AAA","mode":"ambient","opacity":0.5})
    );
}

#[test]
fn no_image_forces_mode_off() {
    let d = TempDir::new("bg");
    let r = save_chat_bg_in(d.path(), &patch(None, Some("flashlight"), None));
    assert_eq!(r.data.unwrap().mode, ChatBgMode::Off);
}

#[test]
fn patch_merges_over_the_current_file() {
    let d = TempDir::new("bg");
    let _ = save_chat_bg_in(d.path(), &patch(Some("img"), Some("flashlight"), Some(0.9)));
    let r = save_chat_bg_in(d.path(), &patch(None, None, Some(0.3)))
        .data
        .unwrap();
    assert_eq!(
        r,
        ChatBg {
            image: "img".into(),
            mode: ChatBgMode::Flashlight,
            opacity: 0.3
        }
    );
    let r = save_chat_bg_in(d.path(), &patch(Some(""), None, None))
        .data
        .unwrap();
    assert_eq!((r.image.as_str(), r.mode), ("", ChatBgMode::Off));
}

#[test]
fn invalid_mode_and_opacity_normalize() {
    let d = TempDir::new("bg");
    let r = save_chat_bg_in(d.path(), &patch(Some("i"), Some("sparkle"), Some(7.0)))
        .data
        .unwrap();
    assert_eq!((r.mode, r.opacity), (ChatBgMode::Off, 0.25));
    for o in [0.0, -1.0, f64::NAN, 1.0001] {
        assert_eq!(
            save_chat_bg_in(d.path(), &patch(Some("i"), None, Some(o)))
                .data
                .unwrap()
                .opacity,
            0.25,
            "{o}"
        );
    }
    assert_eq!(
        save_chat_bg_in(d.path(), &patch(Some("i"), None, Some(1.0)))
            .data
            .unwrap()
            .opacity,
        1.0
    );
}

#[test]
fn load_normalizes_a_hand_edited_file() {
    let d = TempDir::new("bg");
    std::fs::write(
        d.path().join("lucid-chatbg.json"),
        r#"{"image":5,"mode":"flashlight","opacity":"x"}"#,
    )
    .unwrap();
    assert_eq!(
        load_chat_bg_in(d.path()),
        ChatBg {
            image: String::new(),
            mode: ChatBgMode::Flashlight,
            opacity: 0.25
        }
    );
}

#[test]
fn oversized_image_is_refused_with_the_exact_message_and_nothing_written() {
    let d = TempDir::new("bg");
    let big = "x".repeat(MAX_DATAURL + 1);
    let r = save_chat_bg_in(d.path(), &patch(Some(&big), None, None));
    assert!(!r.ok);
    assert_eq!(
        r.error.as_deref(),
        Some(
            "That image is too large (keep it under ~9 MB). Try a smaller or more compressed image."
        )
    );
    assert_eq!(r.data, None);
    assert!(!d.path().join("lucid-chatbg.json").exists());
    assert!(save_chat_bg_in(d.path(), &patch(Some(&"x".repeat(MAX_DATAURL)), None, None)).ok);
}

#[test]
fn save_creates_the_directory_and_reports_io_errors() {
    let d = TempDir::new("bg");
    let nested = d.path().join("a/b");
    assert!(save_chat_bg_in(&nested, &patch(Some("i"), None, None)).ok);
    let file = d.path().join("f");
    std::fs::write(&file, "x").unwrap();
    let r = save_chat_bg_in(&file.join("sub"), &patch(Some("i"), None, None));
    assert!(!r.ok);
    assert!(r.error.is_some_and(|e| !e.is_empty()));
}

#[test]
fn mode_names() {
    assert_eq!(ChatBgMode::Off.as_str(), "off");
    assert_eq!(ChatBgMode::Ambient.as_str(), "ambient");
    assert_eq!(ChatBgMode::Flashlight.as_str(), "flashlight");
}
