#![cfg(feature = "openapi")]
use serde_json::Value;

fn check_refs(root: &Value, value: &Value) {
    if let Some(reference) = value["$ref"].as_str() {
        assert!(
            root.pointer(reference.strip_prefix('#').unwrap()).is_some(),
            "{reference}"
        );
    }
    match value {
        Value::Array(a) => {
            for v in a {
                check_refs(root, v)
            }
        }
        Value::Object(m) => {
            for v in m.values() {
                check_refs(root, v)
            }
        }
        _ => (),
    }
}
#[test]
fn creation_and_moderation_are_separate_contracts() {
    let [("public", public), ("admin", admin)] = recado_server::contract::documents() else {
        panic!()
    };
    for doc in [&public, &admin] {
        check_refs(doc, doc);
    }
    let create = &public["paths"]["/api/v1/sites/{site}/comments"]["post"];
    assert!(create["responses"]["202"].is_object());
    assert!(create["responses"]["201"].is_object());
    assert!(public["components"]["schemas"]["Create"]["properties"]["replyToId"].is_object());
    assert!(public["components"]["schemas"]["Create"]["properties"]["turnstileToken"].is_object());
    assert!(admin["paths"]["/api/v1/admin/sites/{site}/webhooks"]["post"].is_object());
    assert!(admin["components"]["schemas"]["Webhook"]["properties"]["secret"].is_null());
    assert!(admin["paths"]["/api/v1/admin/sites/{site}/anti-spam"]["put"].is_object());
    assert!(public["components"]["schemas"]["Author"]["properties"]["email"].is_object());
    assert!(public["components"]["schemas"]["PublicAuthor"]["properties"]["email"].is_null());
    assert!(
        public["paths"]
            .as_object()
            .unwrap()
            .keys()
            .all(|p| p.starts_with("/api/v1/sites/"))
    );
    let op = &admin["paths"]["/api/v1/admin/sites/{site}/comments/{id}"]["patch"];
    assert!(op["security"][0]["session"].is_array());
    assert!(
        op["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "X-CSRF-Token")
    );
}
