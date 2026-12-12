//! Matching rules and the problems reported for a configuration.

use krout::config::{Config, ServiceState, parse_namespace};
use krout::router::{RouteTable, normalize_host};

fn config(text: &str) -> Config {
    let mut config = Config::default();
    config
        .namespaces
        .insert("default".to_string(), parse_namespace(text).unwrap());
    config
}

const BASIC: &str = r#"
    [services.api]
    default_endpoint = "host"
    [services.api.endpoints]
    host = "http://localhost:3000"
    staging = "https://api.example.com"

    [services.web.endpoints]
    only = "http://localhost:4000"

    [routes.api]
    host = "api.test"
    service = "api"

    [routes.api-v2]
    host = "api.test"
    path_prefix = "/v2"
    service = "web"

    [routes.pinned]
    host = "pinned.test"
    service = "api"
    endpoint = "staging"

    [routes.tenants]
    host = "*.app.test"
    service = "web"

    [routes.deep]
    host = "*.eu.app.test"
    service = "api"
"#;

fn url(table: &RouteTable, host: &str, path: &str) -> Option<String> {
    table
        .lookup(host, path)
        .map(|route| route.target.clone().unwrap().url)
}

#[test]
fn matches_hosts_and_longest_prefix() {
    let table = RouteTable::build(&config(BASIC));
    assert!(table.problems().is_empty(), "{:?}", table.problems());
    assert_eq!(
        url(&table, "api.test", "/").unwrap(),
        "http://localhost:3000"
    );
    assert_eq!(
        url(&table, "API.test:80", "/x").unwrap(),
        "http://localhost:3000"
    );
    assert_eq!(
        url(&table, "api.test", "/v2").unwrap(),
        "http://localhost:4000"
    );
    assert_eq!(
        url(&table, "api.test", "/v2/x").unwrap(),
        "http://localhost:4000"
    );
    assert_eq!(
        url(&table, "api.test", "/v20").unwrap(),
        "http://localhost:3000"
    );
    assert_eq!(url(&table, "unknown.test", "/"), None);
}

#[test]
fn matches_wildcards_by_specificity() {
    let table = RouteTable::build(&config(BASIC));
    assert_eq!(
        url(&table, "acme.app.test", "/").unwrap(),
        "http://localhost:4000"
    );
    assert_eq!(
        url(&table, "a.b.app.test", "/").unwrap(),
        "http://localhost:4000"
    );
    assert_eq!(
        url(&table, "x.eu.app.test", "/").unwrap(),
        "http://localhost:3000"
    );
    assert_eq!(url(&table, "app.test", "/"), None);
}

#[test]
fn state_switches_endpoint_but_not_pinned_routes() {
    let mut config = config(BASIC);
    config.state.services.insert(
        "default/api".to_string(),
        ServiceState {
            endpoint: "staging".to_string(),
        },
    );
    let table = RouteTable::build(&config);
    assert_eq!(
        url(&table, "api.test", "/").unwrap(),
        "https://api.example.com"
    );

    config.state.services.insert(
        "default/api".to_string(),
        ServiceState {
            endpoint: "host".to_string(),
        },
    );
    let table = RouteTable::build(&config);
    assert_eq!(
        url(&table, "pinned.test", "/").unwrap(),
        "https://api.example.com"
    );
}

#[test]
fn stale_state_falls_back_to_default_with_a_problem() {
    let mut config = config(BASIC);
    config.state.services.insert(
        "default/api".to_string(),
        ServiceState {
            endpoint: "gone".to_string(),
        },
    );
    let table = RouteTable::build(&config);
    assert_eq!(
        url(&table, "api.test", "/").unwrap(),
        "http://localhost:3000"
    );
    assert_eq!(table.problems().len(), 1);
}

#[test]
fn reports_problems_and_keeps_broken_routes_visible() {
    let table = RouteTable::build(&config(
        r#"
        [services.multi.endpoints]
        a = "http://localhost:1"
        b = "http://localhost:2"

        [routes.no-service]
        host = "a.test"
        service = "missing"

        [routes.no-default]
        host = "b.test"
        service = "multi"

        [routes.bad-host]
        host = "a.*.test"
        service = "multi"

        [routes.dup-1]
        host = "c.test"
        service = "multi"
        endpoint = "a"

        [routes.dup-2]
        host = "c.test"
        path_prefix = "/"
        service = "multi"
        endpoint = "b"
        "#,
    ));
    assert_eq!(table.problems().len(), 4, "{:?}", table.problems());
    assert!(table.lookup("a.test", "/").unwrap().target.is_err());
    assert!(table.lookup("b.test", "/").unwrap().target.is_err());
    assert_eq!(url(&table, "c.test", "/").unwrap(), "http://localhost:1");
}

#[test]
fn normalizes_hosts() {
    assert_eq!(normalize_host("Api.Test.:8080"), "api.test");
    assert_eq!(normalize_host("[::1]:80"), "[::1]");
    assert_eq!(normalize_host("api.test"), "api.test");
}
