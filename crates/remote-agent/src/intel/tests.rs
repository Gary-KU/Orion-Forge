use super::*;
use serde_json::json;

fn snapshot(feature: Feature, text: &str) -> Request<'_> {
    Request {
        version: VERSION,
        language: Language::Css,
        path: None,
        feature,
        row: 0,
        col: 0,
        text: Cow::Borrowed(text),
    }
}

#[test]
fn only_visible_stylesheet_paths_become_language_ids() {
    for path in ["./index.css", "./src/样式.SCSS", "./style/a.less"] {
        assert!(supported(path), "{path}");
    }
    for path in [
        "/a.css",
        "a.css",
        "./.secret.css",
        "./src/../a.css",
        "./a.css/other",
        "./src//a.css",
        "./src/a.js",
        "./a.css\0",
        "./a.css/.css",
        "./a.css\\x.css",
    ] {
        assert!(!supported(path), "{path:?}");
    }
    let source = "./secret_project/style/test.css";
    let mut request = snapshot(Feature::Definition, "body {}");
    request.language = Language::for_path(source).unwrap();
    let packet = serde_json::to_string(&request).unwrap();
    assert!(!packet.contains("secret_project"));
    assert!(!packet.contains("test.css"));
}

#[test]
fn only_v2_clang_requests_may_name_a_visible_document() {
    for path in [
        "./driver.c",
        "./src/display.h",
        "./src/x.cc",
        "./x.cpp",
        "./x.hpp",
    ] {
        assert!(is_clang(path));
    }
    let mut request = snapshot(Feature::Completion, "a-b");
    request.path = Some(Cow::Borrowed("./board.c"));
    assert!(!request.valid());
    request.language = Language::Clang;
    assert!(!request.valid());
    request.version = CLANG_VERSION;
    request.col = 3;
    assert!(request.valid());
    assert_eq!(prefix_len("./board.c", "a-b", 3), 1);
    assert_eq!(prefix_len("./board.css", "a-b", 3), 3);
    assert!(request.accepts(&Reply::Completions(vec!["board".to_owned()])));
    assert!(!request.accepts(&Reply::Completions(vec!["b-x".to_owned()])));
    let raw = serde_json::to_vec(&request).unwrap();
    assert!(serde_json::from_slice::<Request<'_>>(&raw).unwrap().valid());
    for path in [
        "/source.c",
        "./source.css",
        "./p/../x.c",
        "./.secret/a.h",
        "./credentials/board.c",
        "./src/\u{202e}.c",
    ] {
        request.path = Some(Cow::Borrowed(path));
        assert!(!request.valid(), "{path}");
    }
    request.path = None;
    assert!(!request.valid());
}

#[test]
fn clangd_definition_is_limited_to_the_current_uri_and_valid_utf16() {
    let mut request = snapshot(Feature::Definition, "🙂int");
    request.version = CLANG_VERSION;
    request.language = Language::Clang;
    request.path = Some(Cow::Borrowed("./p/file.c"));
    let path = std::env::current_dir().unwrap().join("file.c");
    let uri = url::Url::from_file_path(&path).unwrap().to_string();
    let location = |uri: &str, start| {
        json!({
            "uri":uri,
            "range":{"start":{"line":0,"character":start},"end":{"line":0,"character":5}}
        })
    };
    let sibling = url::Url::from_file_path(path.with_file_name("elsewhere.h")).unwrap();
    let other = location(sibling.as_str(), 2);
    assert!(matches!(
        clang::target(&other, &path, &request),
        Err(Failure::OtherDocument)
    ));
    assert!(clang::target(&location(&uri, 1), &path, &request).is_err());
    assert_eq!(
        clang::target(&location(&uri, 2), &path, &request).unwrap(),
        Reply::Definition(0, 2)
    );
}

#[test]
fn reject_executable_fields_versions_and_malformed_documents_before_launch() {
    let request = snapshot(Feature::Definition, "body {}");
    let mut packet = serde_json::to_value(&request).unwrap();
    for (field, value) in [
        ("server", json!("/untrusted")),
        ("root", json!("/")),
        ("version", json!(VERSION + 1)),
        ("language", json!("javascript")),
        ("col", json!(99999999)),
        ("row", json!(99999999)),
        ("text", json!("a\0b")),
        ("text", json!("a\rb")),
    ] {
        let old = packet[field].clone();
        packet[field] = value;
        let response = respond(&serde_json::to_vec(&packet).unwrap());
        assert!(matches!(response.result, Err(Failure::Invalid)), "{field}");
        if old.is_null() {
            packet.as_object_mut().unwrap().remove(field);
        } else {
            packet[field] = old;
        }
    }
    let full = "\t".repeat(MAX_TEXT);
    let request = snapshot(Feature::Completion, &full);
    assert!(request.valid());
    assert!(serde_json::to_vec(&request).unwrap().len() <= MAX_REQUEST);
    assert!(!snapshot(Feature::Definition, &"x".repeat(MAX_TEXT + 1)).valid());
}

#[test]
fn zero_based_scalar_input_and_utf16_output_are_checked_separately() {
    let mut request = snapshot(Feature::Definition, "🙂A\r\n中");
    request.col = 2;
    assert!(request.valid());
    request.col = 3;
    assert!(!request.valid());
    request.col = 0;
    for (row, col) in [(0, 0), (0, 2), (0, 3), (1, 1)] {
        assert!(request.accepts(&Reply::Definition(row, col)));
    }
    for (row, col) in [(0, 1), (0, 4), (1, 2), (2, 0), (usize::MAX, usize::MAX)] {
        assert!(!request.accepts(&Reply::Definition(row, col)));
    }
    assert!(!request.accepts(&Reply::Completions(vec![])));
}

#[test]
fn an_untrusted_reply_is_limited_to_plain_prefix_matches() {
    let mut request = snapshot(Feature::Completion, "a { COL");
    request.col = 7;
    let raw = serde_json::to_vec(&Response {
        version: VERSION,
        result: Ok(Reply::Completions(vec!["color".into()])),
    })
    .unwrap();
    assert_eq!(
        request.decode(&raw),
        Ok(Reply::Completions(vec!["color".into()]))
    );
    for text in [
        "",
        "background",
        "color;",
        "color()",
        "color\n",
        "color\u{202e}",
        "color$1",
    ] {
        assert!(!request.accepts(&Reply::Completions(vec![text.into()])));
    }
    for packet in [
        json!({"version":2,"result":{"Ok":{"Completions":[]}}}),
        json!({"version":1,"result":{"Ok":{"Definition":[0,0]}}}),
        json!({"version":1,"result":{"Ok":{"Completions":["color","color"]}}}),
        json!({"version":1,"result":{"Ok":{"Completions":[]}},"command":"ignore"}),
        json!({"version":1,"result":{"Ok":{"Completions":[{"label":"color"}]}}}),
    ] {
        assert!(
            request
                .decode(&serde_json::to_vec(&packet).unwrap())
                .is_err()
        );
    }
}
