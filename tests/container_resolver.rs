//! How long a container's address is reused, refreshed and looked up again.

use std::io;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::join_all;
use krout::docker::{ContainerResolver, EXPIRE_AFTER, REFRESH_AFTER};
use tokio::time::Instant;

const LOOKUP_TIME: Duration = Duration::from_millis(20);
const OLD: &str = "172.20.0.2";
const NEW: &str = "172.20.0.9";

/// A lookup that takes `LOOKUP_TIME`, counts its calls and answers with
/// whatever the test last set.
struct FakeDocker {
    calls: AtomicUsize,
    answer: Mutex<Option<IpAddr>>,
}

impl FakeDocker {
    fn answering(address: &str) -> Arc<FakeDocker> {
        Arc::new(FakeDocker {
            calls: AtomicUsize::new(0),
            answer: Mutex::new(Some(address.parse().unwrap())),
        })
    }

    fn set(&self, address: Option<&str>) {
        *self.answer.lock().unwrap() = address.map(|address| address.parse().unwrap());
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn resolver(self: &Arc<Self>) -> ContainerResolver {
        let docker = self.clone();
        ContainerResolver::new(move |name| {
            let docker = docker.clone();
            Box::pin(async move {
                docker.calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(LOOKUP_TIME).await;
                let answer = *docker.answer.lock().unwrap();
                answer.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, format!("no container `{name}`"))
                })
            })
        })
    }
}

fn address(text: &str) -> IpAddr {
    text.parse().unwrap()
}

async fn settle() {
    tokio::time::sleep(LOOKUP_TIME * 2).await;
}

#[tokio::test(start_paused = true)]
async fn serves_a_fresh_address_without_a_lookup() {
    let docker = FakeDocker::answering(OLD);
    let resolver = docker.resolver();
    assert_eq!(resolver.resolve("web").await.unwrap(), address(OLD));

    docker.set(Some(NEW));
    tokio::time::advance(REFRESH_AFTER - Duration::from_secs(1)).await;
    assert_eq!(resolver.resolve("web").await.unwrap(), address(OLD));
    settle().await;
    assert_eq!(docker.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn refreshes_an_ageing_address_in_the_background() {
    let docker = FakeDocker::answering(OLD);
    let resolver = docker.resolver();
    resolver.resolve("web").await.unwrap();

    docker.set(Some(NEW));
    tokio::time::advance(REFRESH_AFTER + Duration::from_secs(1)).await;
    let asked_at = Instant::now();
    for _ in 0..3 {
        assert_eq!(resolver.resolve("web").await.unwrap(), address(OLD));
    }
    assert_eq!(asked_at.elapsed(), Duration::ZERO, "callers must not wait");

    settle().await;
    assert_eq!(docker.calls(), 2, "one refresh is shared by all callers");
    assert_eq!(resolver.resolve("web").await.unwrap(), address(NEW));
    assert_eq!(docker.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn waits_for_a_lookup_once_the_address_expired() {
    let docker = FakeDocker::answering(OLD);
    let resolver = docker.resolver();
    resolver.resolve("web").await.unwrap();

    docker.set(Some(NEW));
    tokio::time::advance(EXPIRE_AFTER + Duration::from_secs(1)).await;
    let asked_at = Instant::now();
    assert_eq!(resolver.resolve("web").await.unwrap(), address(NEW));
    assert_eq!(asked_at.elapsed(), LOOKUP_TIME);
    assert_eq!(docker.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn concurrent_callers_share_one_lookup() {
    let docker = FakeDocker::answering(OLD);
    let resolver = docker.resolver();
    let results = join_all((0..10).map(|_| resolver.resolve("web"))).await;
    assert!(
        results
            .iter()
            .all(|result| result.as_ref().unwrap() == &address(OLD))
    );
    assert_eq!(docker.calls(), 1);

    let other = join_all((0..3).map(|_| resolver.resolve("api"))).await;
    assert!(other.iter().all(Result::is_ok));
    assert_eq!(docker.calls(), 2, "each name has its own lookup");
}

#[tokio::test(start_paused = true)]
async fn concurrent_callers_share_one_failure() {
    let docker = FakeDocker::answering(OLD);
    docker.set(None);
    let resolver = docker.resolver();
    let results = join_all((0..10).map(|_| resolver.resolve("web"))).await;
    assert!(results.iter().all(|result| {
        result
            .as_ref()
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    }));
    assert_eq!(docker.calls(), 1);

    docker.set(Some(NEW));
    assert_eq!(resolver.resolve("web").await.unwrap(), address(NEW));
    assert_eq!(
        docker.calls(),
        2,
        "a failure is not cached for later callers"
    );
}

#[tokio::test(start_paused = true)]
async fn a_failed_background_refresh_drops_the_address() {
    let docker = FakeDocker::answering(OLD);
    let resolver = docker.resolver();
    resolver.resolve("web").await.unwrap();

    docker.set(None);
    tokio::time::advance(REFRESH_AFTER + Duration::from_secs(1)).await;
    assert_eq!(resolver.resolve("web").await.unwrap(), address(OLD));
    settle().await;
    assert_eq!(docker.calls(), 2);

    assert!(resolver.resolve("web").await.is_err());
    assert_eq!(docker.calls(), 3);
}

#[tokio::test(start_paused = true)]
async fn invalidating_forces_a_lookup_only_for_the_failed_address() {
    let docker = FakeDocker::answering(OLD);
    let resolver = docker.resolver();
    resolver.resolve("web").await.unwrap();

    resolver.invalidate("web", address(NEW));
    resolver.invalidate("unknown", address(OLD));
    resolver.resolve("web").await.unwrap();
    assert_eq!(docker.calls(), 1);

    docker.set(Some(NEW));
    resolver.invalidate("web", address(OLD));
    assert_eq!(resolver.resolve("web").await.unwrap(), address(NEW));
    assert_eq!(docker.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn passes_ip_addresses_through() {
    let docker = FakeDocker::answering(OLD);
    let resolver = docker.resolver();
    assert_eq!(
        resolver.resolve("10.1.2.3").await.unwrap(),
        address("10.1.2.3")
    );
    assert_eq!(docker.calls(), 0);
}
