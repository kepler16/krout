use http::Response;
use http::header::{self, HeaderValue};
use serde_json::json;

use super::Proxy;
use super::response::{ProxyBody, full};

impl Proxy {
    pub(super) fn status_response(&self) -> Response<ProxyBody> {
        let table = self.table.load();
        let routes: Vec<_> = table
            .routes()
            .iter()
            .map(|route| {
                json!({
                    "route": format!("{}/{}", route.namespace, route.name),
                    "host": route.host,
                    "path_prefix": route.display_path(),
                    "service": route.service,
                    "endpoint": route.endpoint,
                    "target": route.target.as_ref().ok().map(|target| target.url.clone()),
                    "problem": route.target.as_ref().err(),
                })
            })
            .collect();
        let agent = self.link.agent();
        let body = json!({
            "version": crate::VERSION,
            "pid": std::process::id(),
            "agent_connected": self.link.is_connected(),
            "agent_dns": agent.map(|agent| agent.dns),
            "agent_http": agent.map(|agent| agent.http),
            "routes": routes,
            "problems": table.problems(),
        });
        let mut response = Response::new(full(format!("{body:#}\n")));
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        response
    }
}
