//! The `krout` binary, run against a private configuration directory.

mod common;

use common::Sandbox;
use serde_json::json;

#[test]
fn manages_services_endpoints_and_routes() {
    let krout = Sandbox::new();

    krout.ok(&[
        "service",
        "add",
        "api",
        "--endpoint",
        "host=http://localhost:3000",
        "--endpoint",
        "grpc=container+h2c://api-1:50051",
    ]);
    krout.ok(&[
        "endpoint",
        "add",
        "api",
        "staging",
        "https://api.example.com",
        "--rewrite-host",
    ]);
    assert_eq!(
        krout.json(&["service", "list", "--json"]),
        json!([{
            "namespace": "default",
            "name": "api",
            "active_endpoint": "host",
            "switched": false,
            "default_endpoint": "host",
            "endpoints": {
                "grpc": { "url": "container+h2c://api-1:50051", "preserve_host": true },
                "host": { "url": "http://localhost:3000", "preserve_host": true },
                "staging": { "url": "https://api.example.com", "preserve_host": false },
            },
        }])
    );

    krout.ok(&["route", "add", "API.test", "--service", "api"]);
    krout.ok(&[
        "route",
        "add",
        "*.api.test",
        "-s",
        "api",
        "--path",
        "/v2",
        "--endpoint",
        "staging",
    ]);
    krout.ok(&["route", "add", "docs.test", "-s", "api", "--name", "docs"]);
    assert_eq!(
        krout.json(&["route", "list", "--json"]),
        json!([
            {
                "namespace": "default",
                "name": "any-api-test-v2",
                "host": "*.api.test",
                "path_prefix": "/v2",
                "service": "api",
                "endpoint": "staging",
                "target": "https://api.example.com",
                "problem": null,
            },
            {
                "namespace": "default",
                "name": "api-test",
                "host": "api.test",
                "path_prefix": "/",
                "service": "api",
                "endpoint": "host",
                "target": "http://localhost:3000",
                "problem": null,
            },
            {
                "namespace": "default",
                "name": "docs",
                "host": "docs.test",
                "path_prefix": "/",
                "service": "api",
                "endpoint": "host",
                "target": "http://localhost:3000",
                "problem": null,
            },
        ])
    );

    let active: Vec<_> = krout
        .json(&["endpoint", "list", "api", "--json"])
        .as_array()
        .unwrap()
        .iter()
        .filter(|endpoint| endpoint["active"] == true)
        .map(|endpoint| endpoint["name"].clone())
        .collect();
    assert_eq!(active, [json!("host")]);

    assert!(
        krout
            .fail(&["service", "rm", "api"])
            .contains("still used by routes")
    );
    assert!(
        krout
            .fail(&["endpoint", "rm", "api", "staging"])
            .contains("pinned by routes")
    );

    krout.ok(&["route", "rm", "any-api-test-v2"]);
    krout.ok(&["endpoint", "rm", "api", "staging"]);
    krout.ok(&["route", "rm", "api-test"]);
    krout.ok(&["route", "rm", "docs"]);
    krout.ok(&["service", "rm", "api"]);
    assert_eq!(krout.json(&["service", "list", "--json"]), json!([]));
    assert_eq!(krout.json(&["route", "list", "--json"]), json!([]));
}

#[test]
fn switching_a_service_is_kept_out_of_its_namespace_file() {
    let krout = Sandbox::new();
    krout.ok(&[
        "service",
        "add",
        "api",
        "-e",
        "host=http://localhost:3000",
        "-e",
        "staging=https://api.example.com",
    ]);
    krout.ok(&["route", "add", "api.test", "-s", "api"]);
    krout.ok(&["route", "add", "pinned.test", "-s", "api", "-e", "host"]);
    let before = krout.read_namespace("default");

    let message = krout.ok(&["service", "use", "api", "staging"]);
    assert!(message.contains("https://api.example.com"), "{message}");
    assert_eq!(krout.read_namespace("default"), before);

    let service = &krout.json(&["service", "list", "--json"])[0];
    assert_eq!(service["active_endpoint"], "staging");
    assert_eq!(service["switched"], true);
    assert_eq!(service["default_endpoint"], "host");

    let routes = krout.json(&["route", "list", "--json"]);
    assert_eq!(routes[0]["target"], "https://api.example.com");
    assert_eq!(
        routes[1]["target"], "http://localhost:3000",
        "a pinned route does not follow"
    );

    krout.ok(&["service", "reset", "api"]);
    let service = &krout.json(&["service", "list", "--json"])[0];
    assert_eq!(service["active_endpoint"], "host");
    assert_eq!(service["switched"], false);

    assert!(
        krout
            .fail(&["service", "use", "api", "missing"])
            .contains("available: host, staging")
    );
    assert!(
        krout
            .fail(&["service", "use", "missing", "host"])
            .contains("does not exist")
    );
}

#[test]
fn removing_the_endpoint_a_service_was_switched_to_falls_back() {
    let krout = Sandbox::new();
    krout.ok(&[
        "service",
        "add",
        "api",
        "-e",
        "a=http://localhost:1",
        "-e",
        "b=http://localhost:2",
    ]);
    krout.ok(&["service", "use", "api", "b"]);
    krout.ok(&["endpoint", "rm", "api", "b"]);

    let service = &krout.json(&["service", "list", "--json"])[0];
    assert_eq!(service["active_endpoint"], "a");
    assert_eq!(service["switched"], false);
}

#[test]
fn namespaces_are_selected_with_a_flag() {
    let krout = Sandbox::new();
    krout.ok(&["service", "add", "api", "-e", "host=http://localhost:3000"]);
    krout.ok(&[
        "service",
        "add",
        "api",
        "-n",
        "shop",
        "-e",
        "host=http://localhost:4000",
    ]);
    krout.ok(&[
        "route",
        "--namespace",
        "shop",
        "add",
        "shop.test",
        "-s",
        "api",
    ]);
    krout.ok(&["service", "use", "api", "host", "-n", "shop"]);

    assert!(krout.namespace_file("default").exists());
    assert!(krout.read_namespace("shop").contains("shop.test"));
    assert!(!krout.read_namespace("default").contains("shop.test"));

    let namespaces = |arguments: &[&str]| -> Vec<String> {
        krout
            .json(arguments)
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["namespace"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        namespaces(&["service", "list", "--json"]),
        ["default", "shop"]
    );
    assert_eq!(
        namespaces(&["service", "list", "--json", "-n", "shop"]),
        ["shop"]
    );
    assert_eq!(namespaces(&["route", "list", "--json"]), ["shop"]);
    assert_eq!(
        namespaces(&["route", "list", "--json", "-n", "default"]),
        Vec::<String>::new()
    );
    assert_eq!(
        namespaces(&["endpoint", "list", "api", "--json"]),
        ["default", "shop"]
    );

    let error = krout.fail(&[
        "service",
        "add",
        "shop/web",
        "-e",
        "host=http://localhost:1",
    ]);
    assert!(error.contains("--namespace"), "{error}");
    assert!(
        krout
            .fail(&["route", "add", "web.test", "-s", "api", "-n", "missing"])
            .contains("does not exist")
    );
}

#[test]
fn rejects_input_it_cannot_serve() {
    let krout = Sandbox::new();
    krout.ok(&["service", "add", "api", "-e", "host=http://localhost:3000"]);

    let cases: &[(&[&str], &str)] = &[
        (
            &["service", "add", "api", "-e", "host=http://localhost:1"],
            "already exists",
        ),
        (&["service", "add", "web"], "at least one endpoint"),
        (
            &["service", "add", "web", "-e", "host"],
            "expected name=url",
        ),
        (
            &["service", "add", "web", "-e", "host=ftp://x"],
            "unsupported scheme",
        ),
        (
            &[
                "service",
                "add",
                "web",
                "-e",
                "a=http://x",
                "--default",
                "b",
            ],
            "not one of the given",
        ),
        (
            &["service", "add", "bad name", "-e", "a=http://x"],
            "invalid service name",
        ),
        (
            &["endpoint", "add", "api", "host", "http://localhost:2"],
            "already has an endpoint",
        ),
        (
            &["endpoint", "add", "missing", "x", "http://localhost:2"],
            "does not exist",
        ),
        (
            &["endpoint", "add", "api", "tls", "container+https://x:443"],
            "unsupported scheme",
        ),
        (&["route", "add", "a.*.test", "-s", "api"], "wildcard"),
        (
            &["route", "add", "api.test", "-s", "api", "--path", "v1"],
            "must start with `/`",
        ),
        (
            &["route", "add", "api.test", "-s", "missing"],
            "does not exist",
        ),
        (
            &["route", "add", "api.test", "-s", "api", "-e", "missing"],
            "has no endpoint",
        ),
        (&["route", "rm", "missing"], "does not exist"),
    ];
    for (arguments, expected) in cases {
        let error = krout.fail(arguments);
        assert!(
            error.contains(expected),
            "`{}` printed: {error}",
            arguments.join(" ")
        );
    }

    krout.ok(&["route", "add", "api.test", "-s", "api"]);
    assert!(
        krout
            .fail(&["route", "add", "api.test", "-s", "api"])
            .contains("already exists")
    );
    assert_eq!(
        krout
            .json(&["route", "list", "--json"])
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn edits_keep_comments_and_layout_written_by_hand() {
    let krout = Sandbox::new();
    krout.write_namespace(
        "team",
        "# shared by the team\n\
         [services.api]\n\
         default_endpoint = \"host\"\n\
         endpoints = { host = \"http://localhost:3000\" } # inline\n",
    );

    krout.ok(&[
        "endpoint",
        "add",
        "api",
        "staging",
        "https://api.example.com",
        "-n",
        "team",
    ]);
    krout.ok(&["route", "add", "api.test", "-s", "api", "-n", "team"]);

    let text = krout.read_namespace("team");
    assert!(text.starts_with("# shared by the team\n"), "{text}");
    assert!(text.contains("# inline"), "{text}");
    assert_eq!(
        krout.json(&["route", "list", "--json"])[0]["target"],
        "http://localhost:3000"
    );
    assert_eq!(
        krout
            .json(&["endpoint", "list", "--json"])
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn reports_problems_in_files_written_by_hand() {
    let krout = Sandbox::new();
    krout.write_namespace(
        "default",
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
        "#,
    );

    let status = krout.json(&["status", "--json"]);
    assert_eq!(status["routes"], 2);
    assert_eq!(status["daemon"]["state"], "stopped");
    assert_eq!(status["agent"]["connected"], false);
    let problems = status["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 2, "{problems:?}");

    let routes = krout.json(&["route", "list", "--json"]);
    assert!(
        routes[0]["problem"]
            .as_str()
            .unwrap()
            .contains("is not defined")
    );
    assert!(
        routes[1]["problem"]
            .as_str()
            .unwrap()
            .contains("no default_endpoint")
    );
    assert_eq!(routes[0]["target"], json!(null));

    krout.write_namespace("broken", "[services.api.endpoints\n");
    let status = krout.json(&["status", "--json"]);
    assert_eq!(status["routes"], json!(null));
    assert!(
        status["problems"][0]
            .as_str()
            .unwrap()
            .contains("broken.toml")
    );
    assert!(krout.fail(&["route", "list"]).contains("broken.toml"));
}

#[test]
fn works_before_anything_is_configured() {
    let krout = Sandbox::new();
    assert_eq!(krout.json(&["service", "list", "--json"]), json!([]));
    assert_eq!(krout.json(&["endpoint", "list", "--json"]), json!([]));
    assert_eq!(krout.json(&["route", "list", "--json"]), json!([]));
    assert_eq!(krout.ok(&["service", "list"]), "");
    assert!(krout.ok(&["status"]).contains("daemon   not running"));
    assert_eq!(
        krout.ok(&["daemon", "stop"]).trim(),
        "the daemon is not running"
    );
}

#[test]
fn reports_its_version() {
    let krout = Sandbox::new();
    assert_eq!(
        krout.ok(&["--version"]).trim(),
        format!("krout {}", krout::VERSION)
    );
    assert_eq!(
        krout::docker::agent_container::default_image(),
        format!("ghcr.io/kepler16/krout:{}", krout::VERSION),
        "the agent image is published under the same version"
    );
}

#[test]
fn prints_completion_scripts() {
    let krout = Sandbox::new();
    for shell in ["bash", "elvish", "fish", "powershell", "zsh"] {
        let script = krout.ok(&["completions", shell]);
        assert!(script.contains("krout"), "{shell}: {script}");
        assert!(script.contains("namespace"), "{shell}: {script}");
    }
    assert!(
        krout
            .ok(&["completions", "fish"])
            .contains("complete -c krout")
    );
    assert!(krout.fail(&["completions", "tcsh"]).contains("tcsh"));
}
