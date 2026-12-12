//! The HTTP reverse proxy.

mod container;
mod forward;
mod headers;
mod response;
mod status;

use std::convert::Infallible;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use http::header::HeaderValue;
use http::{Request, Response, StatusCode};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto;
use tokio::io::{AsyncRead, AsyncWrite};
use tracing::{Level, debug, enabled, info, warn};

use crate::docker::ContainerResolver;
use crate::router::{RouteTable, normalize_host};
use crate::tunnel::Link;

use container::AgentConnector;
use headers::request_host;
use response::{error_chain, text_response};

pub use response::ProxyBody;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

pub struct Proxy {
    table: ArcSwap<RouteTable>,
    direct: Client<HttpsConnector<HttpConnector>, Incoming>,
    h2c: Client<HttpConnector, Incoming>,
    container: Client<AgentConnector, Incoming>,
    container_h2c: Client<AgentConnector, Incoming>,
    link: Arc<Link>,
    status_host: String,
}

impl Proxy {
    pub fn new(table: RouteTable, link: Arc<Link>, status_host: String) -> Arc<Proxy> {
        // rustls deprecates ring only because it lacks post-quantum key
        // exchange, which does not matter for calling development upstreams.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let _ = rustls::crypto::CryptoProvider::install_default((*provider).clone());

        let mut http = HttpConnector::new();
        http.set_connect_timeout(Some(CONNECT_TIMEOUT));
        http.set_nodelay(true);
        http.enforce_http(false);

        let tls = match hyper_rustls::HttpsConnectorBuilder::new().with_native_roots() {
            Ok(builder) => builder,
            Err(error) => {
                warn!(%error, "no system certificate roots found; https endpoints will fail");
                let config = rustls::ClientConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()
                    .expect("the default provider supports the default protocol versions")
                    .with_root_certificates(rustls::RootCertStore::empty())
                    .with_no_client_auth();
                hyper_rustls::HttpsConnectorBuilder::new().with_tls_config(config)
            }
        };
        let https = tls
            .https_or_http()
            .enable_http1()
            .enable_http2()
            .wrap_connector(http.clone());

        let agent_connector = AgentConnector {
            link: link.clone(),
            containers: Arc::new(ContainerResolver::default()),
        };

        Arc::new(Proxy {
            table: ArcSwap::from_pointee(table),
            direct: Client::builder(TokioExecutor::new())
                .pool_idle_timeout(POOL_IDLE_TIMEOUT)
                .build(https),
            h2c: Client::builder(TokioExecutor::new())
                .pool_idle_timeout(POOL_IDLE_TIMEOUT)
                .http2_only(true)
                .build(http),
            container: Client::builder(TokioExecutor::new())
                .pool_idle_timeout(POOL_IDLE_TIMEOUT)
                .build(agent_connector.clone()),
            container_h2c: Client::builder(TokioExecutor::new())
                .pool_idle_timeout(POOL_IDLE_TIMEOUT)
                .http2_only(true)
                .build(agent_connector),
            link,
            status_host,
        })
    }

    pub fn set_table(&self, table: RouteTable) {
        self.table.store(Arc::new(table));
    }

    pub async fn serve_connection<I>(self: Arc<Self>, io: I, peer: IpAddr)
    where
        I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let service = service_fn(move |request| {
            let proxy = self.clone();
            async move { Ok::<_, Infallible>(proxy.handle(request, peer).await) }
        });
        let result = auto::Builder::new(TokioExecutor::new())
            .serve_connection_with_upgrades(TokioIo::new(io), service)
            .await;
        if let Err(error) = result {
            debug!(%peer, %error, "connection closed with an error");
        }
    }

    async fn handle(&self, request: Request<Incoming>, peer: IpAddr) -> Response<ProxyBody> {
        let host_header = request_host(&request);
        let host = host_header
            .as_ref()
            .and_then(|value| value.to_str().ok())
            .map(normalize_host)
            .unwrap_or_default();

        // Status probes from the command line would otherwise fill the log.
        if host == self.status_host {
            return self.status_response();
        }
        let logged = enabled!(target: "krout::access", Level::INFO).then(|| {
            (
                Instant::now(),
                request.method().clone(),
                request.uri().path().to_string(),
            )
        });
        let (response, upstream) = self.dispatch(request, peer, &host, host_header).await;
        if let Some((started, method, path)) = logged {
            info!(
                target: "krout::access",
                %method,
                host,
                path,
                status = response.status().as_u16(),
                upstream,
                elapsed_ms = started.elapsed().as_millis() as u64,
            );
        }
        response
    }

    async fn dispatch(
        &self,
        request: Request<Incoming>,
        peer: IpAddr,
        host: &str,
        host_header: Option<HeaderValue>,
    ) -> (Response<ProxyBody>, String) {
        let table = self.table.load_full();
        let Some(route) = table.lookup(host, request.uri().path()) else {
            let message = format!(
                "krout: no route for host `{host}` and path `{}`\n",
                request.uri().path()
            );
            return (
                text_response(StatusCode::NOT_FOUND, message),
                "-".to_string(),
            );
        };
        let target = match &route.target {
            Ok(target) => target,
            Err(error) => {
                let message = format!("krout: {error}\n");
                return (
                    text_response(StatusCode::SERVICE_UNAVAILABLE, message),
                    "-".to_string(),
                );
            }
        };
        match self.forward(request, peer, host_header, target).await {
            Ok(response) => (response, target.url.clone()),
            Err(error) => {
                let reason = error_chain(error.as_ref());
                warn!(upstream = target.url, reason, "upstream request failed");
                let message = format!("krout: request to {} failed: {reason}\n", target.url);
                (
                    text_response(StatusCode::BAD_GATEWAY, message),
                    target.url.clone(),
                )
            }
        }
    }
}
