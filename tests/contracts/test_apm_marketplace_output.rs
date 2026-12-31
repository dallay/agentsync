use agentsync::apm::marketplace::{
    MarketplaceComponentPreview, MarketplaceSearchReport, MarketplaceSearchResult,
};

#[test]
fn marketplace_search_json_is_versioned_and_deterministic() {
    let report = MarketplaceSearchReport {
        schema_version: 1,
        query: "engineering".to_string(),
        source: "https://github.com/example/marketplace".to_string(),
        requested_ref: "main".to_string(),
        resolved_revision: "0123456789abcdef0123456789abcdef01234567".to_string(),
        warnings: vec!["Marketplace catalog did not declare a publisher.".to_string()],
        results: vec![MarketplaceSearchResult {
            name: "engineering".to_string(),
            version: Some("1.2.3".to_string()),
            publisher: None,
            marketplace_path: "plugins/engineering".to_string(),
            components: MarketplaceComponentPreview {
                compatible: vec!["review".to_string()],
                requires_approval: vec!["safe-fixture".to_string()],
                unsupported: Vec::new(),
            },
        }],
    };

    let first = serde_json::to_string(&report).unwrap();
    let second = serde_json::to_string(&report).unwrap();

    assert_eq!(first, second);
    assert_eq!(
        first,
        r#"{"schema_version":1,"query":"engineering","source":"https://github.com/example/marketplace","requested_ref":"main","resolved_revision":"0123456789abcdef0123456789abcdef01234567","warnings":["Marketplace catalog did not declare a publisher."],"results":[{"name":"engineering","version":"1.2.3","publisher":null,"marketplace_path":"plugins/engineering","components":{"compatible":["review"],"requires_approval":["safe-fixture"],"unsupported":[]}}]}"#
    );
}
