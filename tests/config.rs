//! Reading namespace files and endpoint urls.

mod common;

use common::Sandbox;
use krout::config::{Endpoint, Loader, Protocol, Target, parse_namespace};

fn target(url: &str) -> anyhow::Result<Target> {
    Target::parse(&Endpoint::Url(url.to_string()))
}

#[test]
fn parses_a_namespace_with_both_endpoint_forms() {
    let namespace = parse_namespace(
        r#"
        [services.api]
        default_endpoint = "host"

        [services.api.endpoints]
        host = "http://localhost:3000"
        staging = { url = "https://api.example.com", preserve_host = false }

        [routes.api]
        host = "api.test"
        service = "api"
        "#,
    )
    .unwrap();
    let service = &namespace.services["api"];
    assert_eq!(service.default_endpoint.as_deref(), Some("host"));
    assert!(service.endpoints["host"].preserve_host());
    assert!(!service.endpoints["staging"].preserve_host());
    assert_eq!(
        service.endpoints["staging"].url(),
        "https://api.example.com"
    );
    assert_eq!(namespace.routes["api"].path_prefix, None);
}

#[test]
fn rejects_unknown_fields_and_invalid_names() {
    assert!(parse_namespace("[routes.api]\nhost = \"a.test\"\nservice = \"a\"\nfoo = 1").is_err());
    assert!(parse_namespace("[services.\"a/b\".endpoints]\nx = \"http://localhost:1\"").is_err());
    assert!(parse_namespace("[services.api.endpoints]\n\"x y\" = \"http://localhost:1\"").is_err());
}

#[test]
fn parses_endpoint_urls() {
    let parsed = target("http://localhost:3000/base/").unwrap();
    assert_eq!((parsed.protocol, parsed.container), (Protocol::Http, false));
    assert_eq!((parsed.host.as_str(), parsed.port), ("localhost", 3000));
    assert_eq!(parsed.base_path, "/base");

    let parsed = target("https://api.example.com").unwrap();
    assert_eq!((parsed.protocol, parsed.port), (Protocol::Https, 443));
    assert_eq!(parsed.base_path, "");

    let parsed = target("h2c://localhost:50051").unwrap();
    assert_eq!((parsed.protocol, parsed.container), (Protocol::H2c, false));

    for url in [
        "container://my_app-1:8080",
        "container+http://my_app-1:8080",
    ] {
        let parsed = target(url).unwrap();
        assert_eq!((parsed.protocol, parsed.container), (Protocol::Http, true));
        assert_eq!((parsed.host.as_str(), parsed.port), ("my_app-1", 8080));
    }

    let parsed = target("container+h2c://spicedb-1:50051").unwrap();
    assert_eq!((parsed.protocol, parsed.container), (Protocol::H2c, true));
    assert_eq!(target("container://web").unwrap().port, 80);
}

#[test]
fn rejects_endpoint_urls_it_cannot_serve() {
    for url in [
        "container+https://x:443",
        "ftp://x",
        "localhost:3000",
        "http://",
        "http://localhost:3000/?debug=1",
    ] {
        assert!(target(url).is_err(), "{url} should be rejected");
    }
}

#[test]
fn keeps_the_last_good_version_of_a_file_that_breaks() {
    let sandbox = Sandbox::new();
    let paths = sandbox.paths();
    let valid = "[services.api.endpoints]\nhost = \"http://localhost:3000\"\n";
    sandbox.write_namespace("default", valid);
    sandbox.write_namespace(
        "other",
        "[services.web.endpoints]\nhost = \"http://localhost:1\"\n",
    );

    let mut loader = Loader::default();
    let (config, errors) = loader.load(&paths);
    assert!(errors.is_empty());
    assert_eq!(config.namespaces.len(), 2);

    sandbox.write_namespace("default", "[services.api.endpoints\n");
    sandbox.write_namespace(
        "other",
        "[services.web.endpoints]\nhost = \"http://localhost:2\"\n",
    );
    let (config, errors) = loader.load(&paths);
    assert_eq!(errors.len(), 1);
    assert_eq!(
        config.namespaces["default"].services["api"].endpoints["host"].url(),
        "http://localhost:3000",
        "the broken file keeps its previous contents"
    );
    assert_eq!(
        config.namespaces["other"].services["web"].endpoints["host"].url(),
        "http://localhost:2",
        "other files still update"
    );

    sandbox.write_namespace("broken-from-the-start", "nonsense");
    let (config, errors) = loader.load(&paths);
    assert_eq!(errors.len(), 2);
    assert!(!config.namespaces.contains_key("broken-from-the-start"));
}
