use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use http::Uri;
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

use crate::docker::ContainerResolver;
use crate::tunnel::Link;

/// Connects to `container://` endpoints through the docker agent.
#[derive(Clone)]
pub(super) struct AgentConnector {
    pub(super) link: Arc<Link>,
    pub(super) containers: Arc<ContainerResolver>,
}

impl tower_service::Service<Uri> for AgentConnector {
    type Response = TokioIo<TcpStream>;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<Self::Response>> + Send>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, uri: Uri) -> Self::Future {
        let link = self.link.clone();
        let containers = self.containers.clone();
        Box::pin(async move {
            let name = uri.host().unwrap_or_default().to_string();
            let port = uri.port_u16().unwrap_or(80);
            if !link.is_connected() {
                return Err(io::Error::new(
                    io::ErrorKind::NotConnected,
                    "the krout docker agent is not connected (see `krout docker enable`)",
                ));
            }
            let address = containers.resolve(&name).await?;
            match link.dial(SocketAddr::new(address, port)).await {
                Ok(stream) => Ok(TokioIo::new(stream)),
                Err(error) => {
                    containers.invalidate(&name, address);
                    Err(error)
                }
            }
        })
    }
}
