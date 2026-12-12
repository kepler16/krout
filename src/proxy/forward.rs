use std::net::IpAddr;

use http::header::{self, HeaderValue};
use http::{Request, Response, StatusCode, Uri, Version};
use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use tracing::debug;

use super::Proxy;
use super::headers::{
    X_FORWARDED_HOST, X_FORWARDED_PROTO, append_forwarded_for, strip_hop_headers, upgrade_type,
};
use super::response::{BoxError, ProxyBody, empty};
use crate::config::{Protocol, Target};

impl Proxy {
    pub(super) async fn forward(
        &self,
        mut request: Request<Incoming>,
        peer: IpAddr,
        host_header: Option<HeaderValue>,
        target: &Target,
    ) -> Result<Response<ProxyBody>, BoxError> {
        let upgrade = upgrade_type(request.headers());
        let downstream_upgrade = upgrade.as_ref().map(|_| hyper::upgrade::on(&mut request));

        let path_and_query = request
            .uri()
            .path_and_query()
            .map(|value| value.as_str())
            .unwrap_or("/");
        let scheme = match target.protocol {
            Protocol::Https => "https",
            Protocol::Http | Protocol::H2c => "http",
        };
        let uri: Uri = format!(
            "{scheme}://{}:{}{}{path_and_query}",
            target.host, target.port, target.base_path
        )
        .parse()?;

        let headers = request.headers_mut();
        strip_hop_headers(headers);
        if let Some(protocol) = &upgrade {
            headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
            headers.insert(header::UPGRADE, protocol.clone());
        }
        match &host_header {
            Some(value) if target.preserve_host => {
                headers.insert(header::HOST, value.clone());
            }
            _ => {
                // The client fills in the upstream authority when Host is absent.
                headers.remove(header::HOST);
            }
        }
        append_forwarded_for(headers, peer);
        if let Some(value) = &host_header {
            headers.insert(X_FORWARDED_HOST, value.clone());
        }
        headers.insert(X_FORWARDED_PROTO, HeaderValue::from_static("http"));

        *request.uri_mut() = uri;
        *request.version_mut() = match target.protocol {
            Protocol::H2c => Version::HTTP_2,
            Protocol::Http | Protocol::Https => Version::HTTP_11,
        };

        let mut response = match (target.protocol, target.container) {
            (Protocol::Http | Protocol::Https, false) => self.direct.request(request).await?,
            (Protocol::H2c, false) => self.h2c.request(request).await?,
            (Protocol::Http | Protocol::Https, true) => self.container.request(request).await?,
            (Protocol::H2c, true) => self.container_h2c.request(request).await?,
        };

        if response.status() == StatusCode::SWITCHING_PROTOCOLS {
            if let Some(downstream) = downstream_upgrade {
                let upstream = hyper::upgrade::on(&mut response);
                tokio::spawn(async move {
                    match tokio::try_join!(downstream, upstream) {
                        Ok((downstream, upstream)) => {
                            let mut downstream = TokioIo::new(downstream);
                            let mut upstream = TokioIo::new(upstream);
                            let _ =
                                tokio::io::copy_bidirectional(&mut downstream, &mut upstream).await;
                        }
                        Err(error) => {
                            debug!(%error, "protocol upgrade failed");
                        }
                    }
                });
            }
            let (parts, _) = response.into_parts();
            return Ok(Response::from_parts(parts, empty()));
        }

        strip_hop_headers(response.headers_mut());
        *response.version_mut() = Version::HTTP_11;
        Ok(response.map(|body| body.map_err(BoxError::from).boxed()))
    }
}
