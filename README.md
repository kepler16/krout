<p align="center">
  <img src="./assets/logo.svg" width="128" alt="krout logo" />
</p>

# krout

A reverse proxy and DNS server for stable local `.test` domains. Routes map hosts and paths to services, and a service
can be switched between several endpoints (a process on the host, a container, a remote environment) without touching
the routes.

One native binary does the work. Docker is only needed when containers must reach the routes or when a route points at a
container.

---

### Index

- [**Installation**](#installation)
- [**Initial Setup**](#initial-setup)
- [**Getting Started**](#getting-started)
- [**Concepts**](#concepts)
  - [**Services**](#services)
  - [**Endpoints**](#endpoints)
  - [**Routes**](#routes)
  - [**Namespaces**](#namespaces)
- [**Configuration**](#configuration)
- [**Commands**](#commands)
- [**Docker**](#docker)
- [**Development**](#development)

---

## Installation

#### Homebrew

```bash
brew install kepler16/tap/krout
```

#### Binaries

You can get the binaries directly from the [GitHub releases](https://github.com/kepler16/krout/releases) page. Download
the archive for your platform, extract it and put the `krout` binary on your `PATH`.

| Platform             | Archive                    |
| -------------------- | -------------------------- |
| Linux, x86_64        | `krout-linux-amd64.tar.gz` |
| Linux, arm64         | `krout-linux-arm64.tar.gz` |
| macOS, Intel         | `krout-macos-amd64.tar.gz` |
| macOS, Apple silicon | `krout-macos-arm64.tar.gz` |

The Linux binaries are statically linked.

#### From source

With a Rust toolchain and [just](https://github.com/casey/just) installed you can build krout yourself:

```bash
just install
```

This builds a release binary and copies it to `~/.local/bin`. A binary built from source reports the version `dev`, and
needs a locally built agent image before it can be used with [Docker](#docker).

---

## Initial Setup

If this is your first time using krout on your machine then there are two things you will need to configure before the
daemon can serve anything:

- Your system needs to resolve `.test` domains through krout's DNS server. The daemon runs this DNS server for you on
  `127.0.0.1:5343`, and it answers every name under `.test` with `127.0.0.1`.
- The daemon needs to be able to bind port 80.

krout does not change system configuration, so these steps are yours to apply. How they should be configured depends on
your operating system.

### `macOS`

On macOS, you need to configure the native resolver to use the nameserver at `127.0.0.1:5343` when resolving `.test`
domains. This is done by creating a file at `/etc/resolver/test` with the contents:

```
nameserver 127.0.0.1
port 5343
```

You can run the following script to do this automatically:

```bash
sudo mkdir -p /etc/resolver
printf 'nameserver 127.0.0.1\nport 5343\n' | sudo tee /etc/resolver/test > /dev/null
```

macOS only lets an unprivileged process bind port 80 when it listens on every interface, so on macOS the daemon listens
on `0.0.0.0:80` by default and there is nothing more to configure.

Now you can start the daemon:

```bash
krout daemon start
```

### `Linux`

Linux doesn't have a completely standard way of handling DNS and so this setup will depend a bit on your particular
system. A very common DNS resolver on Linux is `systemd-resolved` and so below is a guide on how to get set up using
this. If you don't use `systemd-resolved` then you will need to configure your system to send queries for `.test`
domains to `127.0.0.1:5343` however is appropriate for you.

Edit your `/etc/systemd/resolved.conf` file and add the following to the `[Resolve]` section:

```ini
[Resolve]
DNS=127.0.0.1:5343
Domains=~test
```

This configures `systemd-resolved` to use the DNS server running at `127.0.0.1:5343` to resolve `.test` domains. Apply
the changes by restarting the `systemd-resolved` service:

```bash
sudo systemctl restart systemd-resolved
```

Next, the daemon needs to be allowed to bind port 80. An unprivileged process can do this when
`net.ipv4.ip_unprivileged_port_start` is 80 or lower, which you can check with:

```bash
sysctl net.ipv4.ip_unprivileged_port_start
```

If it is higher, grant the binary the capability instead:

```bash
sudo setcap cap_net_bind_service=+ep "$(realpath "$(command -v krout)")"
```

The capability is attached to the file, so it needs to be granted again whenever the binary is replaced by an upgrade.

Now you can start the daemon:

```bash
krout daemon start
```

> [!NOTE]
>
> The DNS server binds port `5343` by default. If you would like to change this you can start the daemon with a
> different address by running `krout daemon start --dns 127.0.0.1:<custom-port>`. You will then also need to update
> your `/etc/systemd/resolved.conf` file to match.
>
> The same goes for port 80, which can be changed with `--http`.

### Checking your setup

`krout status` tells you whether the daemon is running and which addresses it is serving on:

```bash
krout status
```

A running daemon also serves its live routes at `http://krout.test`. If the following prints some JSON then both the DNS
server and the proxy are working:

```bash
curl http://krout.test
```

A daemon started with `krout daemon start` does not come back after a reboot. See
[Running with systemd](#running-with-systemd) to have it started for you.

---

## Getting Started

This guide walks through putting a service behind a `.test` domain and then switching where that domain routes to. It
assumes the daemon is running, as described under [Initial Setup](#initial-setup).

Say you are working on an API that you run on your machine on port 3000, and that is also deployed to a staging
environment. Start by creating a [service](#services) for it with an [endpoint](#endpoints) for the copy running on your
machine:

```bash
krout service add api --endpoint host=http://localhost:3000
```

Then add a second endpoint for the copy running in staging. Remote services usually sit behind a load balancer that
expects their own domain in the `Host` header, which is what `--rewrite-host` is for:

```bash
krout endpoint add api staging https://api.staging.example.com --rewrite-host
```

Now add a [route](#routes) to give the service a domain:

```bash
krout route add api.test --service api
```

Requests to `api.test` are now served by the process on your machine, because the first endpoint of a service is its
default:

```bash
curl http://api.test/
```

You can switch the service over to staging at any time. This takes effect immediately and no routes need to change:

```bash
krout service use api staging    # api.test is now served by staging
krout service reset api          # and back to the default endpoint
```

The `list` commands show you what is defined and where everything currently routes to:

```bash
krout service list
krout route list
```

#### Where to go from here

- The commands above wrote your service and route to `~/.config/krout/conf.d/default.toml`. You can also write these
  files by hand, or have another tool generate them. See [Configuration](#configuration).
- If your services run in containers, or your containers need to reach your `.test` domains, see [Docker](#docker).
- To keep the daemon running across reboots, see [Running with systemd](#running-with-systemd).

---

## Concepts

The core idea behind krout is to identify services with stable `.test` domains and then to have a flexible means of
swapping out which endpoint a domain routes traffic to. This is typically how services are run in production
environments, and there is no reason not to do it locally too.

One of the main benefits of this is the significant simplification of service configuration. Services can be configured
statically (committed to code/configuration) with the domains of other services they need to communicate with regardless
of where those services are running or what their ip:port combinations are.

These domains are stable across all developers' machines and don't change when a developer needs to alter how or where
they are running any particular service.

The configuration is made up of [services](#services), [endpoints](#endpoints) and [routes](#routes), which are grouped
into [namespaces](#namespaces).

## Services

A service is a stable name around a set of [endpoints](#endpoints), one of which is active. A service is configured with
a `default_endpoint` to which all traffic is routed by default. It can be left out when the service has only one
endpoint.

Services are referenced by [routes](#routes). This allows swapping which endpoint a service is routing to without having
to reconfigure individual routes.

The active endpoint is changed with `krout service use` and put back to the default with `krout service reset`.
`krout service use` records its choice in `~/.local/state/krout/state.toml`, so switching never rewrites a declarative
file.

## Endpoints

An endpoint is defined as part of a [service](#services) and is a URL that can serve requests. This can be a process on
the host machine, a container or some remote service in the cloud.

The scheme of the URL decides how the endpoint is reached:

| Scheme                       | Meaning                                                   |
| ---------------------------- | --------------------------------------------------------- |
| `http://`, `https://`        | Dialled from the host. HTTPS uses the system trust store. |
| `h2c://`                     | HTTP/2 without TLS, for gRPC services.                    |
| `container://name:port`      | HTTP to a container, reached through the docker agent.    |
| `container+http://name:port` | The same, spelled out.                                    |
| `container+h2c://name:port`  | HTTP/2 without TLS to a container, for gRPC.              |

The daemon runs on the host, so `localhost` addresses the host and a process listening there needs nothing more than
`http://localhost:<port>`.

A container is named by its container name or ID. A compose service called `api` in project `shop` is the container
`shop-api-1`. Container endpoints need the docker agent to be running, see [Docker](#docker).

Requests keep their original `Host` header. Set `preserve_host = false` on an endpoint (or pass `--rewrite-host` to
`krout endpoint add`) to send the endpoint's own host instead, which remote services behind a virtual-host load balancer
usually need. `X-Forwarded-For`, `X-Forwarded-Host` and `X-Forwarded-Proto` are always set.

## Routes

A route is an HTTP routing rule made up of a host and an optional path prefix. A route points to a [service](#services)
and sends requests to whichever endpoint is active on the service. A route may also pin a specific
[endpoint](#endpoints) of the service, in which case switching the service does not affect it.

When several routes could serve a request, these rules decide between them:

- An exact host beats a wildcard, and a longer wildcard suffix beats a shorter one.
- `*.api.test` matches any depth of subdomain but not `api.test` itself.
- Within a host the longest matching path prefix wins. Prefixes match whole segments, so `/v1` matches `/v1/users` but
  not `/v10`.
- The path is passed to the endpoint unchanged.

## Namespaces

A namespace is one file in `conf.d`. Names only need to be unique within a namespace, and a route refers to services in
its own namespace.

This keeps the configuration of separate projects and tools apart. [kl](https://github.com/kepler16/kl), for example,
writes the services and routes of each of its modules to a namespace of their own.

The `service`, `endpoint` and `route` commands act on the `default` namespace unless you pass `--namespace` (`-n`).

---

## Configuration

Declarative files live in `~/.config/krout/conf.d/<namespace>.toml`. The daemon watches the directory and applies
changes as they are saved. A file that fails to parse keeps its last good version until it is fixed.

```toml
[services.api]
default_endpoint = "host"

[services.api.endpoints]
host = "http://localhost:3000"
container = "container://api-1:3000"
grpc = "h2c://localhost:50051"
grpc_container = "container+h2c://spicedb-1:50051"
staging = { url = "https://api.staging.example.com", preserve_host = false }

[routes.api]
host = "api.test"    # or "*.api.test"
path_prefix = "/v1"  # optional, defaults to "/"
service = "api"
endpoint = "staging" # optional pin
```

The configuration directory, and the state directory that `krout service use` writes to, can be moved with
`--config-dir` and `--state-dir`, or with `KROUT_CONFIG_DIR` and `KROUT_STATE_DIR`.

## Commands

The `service`, `endpoint` and `route` commands act on the `default` namespace. Pass `--namespace` (`-n`) to act on
another one:

```sh
krout service add api -n shop --endpoint host=http://localhost:4000
krout route add shop.test -n shop --service api
krout service use api host -n shop
```

The `list` commands show every namespace unless `-n` narrows them to one.

```
krout service add <service> --endpoint name=url... [--default name]
krout service use <service> <endpoint>
krout service reset <service>
krout service list [--json] | rm <service>

krout endpoint add <service> <name> <url> [--rewrite-host]
krout endpoint list [service] [--json] | rm <service> <name>

krout route add <host> --service <service> [--path /prefix] [--endpoint name]
                       [--name name]
krout route list [--json] | rm <route>

krout namespace list [--json] | rm <namespace>

krout daemon run | start [--http addr]... [--dns addr] [--tunnel addr] [--tld test]
                         [--access-log]
krout daemon stop
krout status [--json]
krout docker enable [--image image] [--upstream ip]... | disable | agent
krout completions bash | elvish | fish | powershell | zsh
```

### Cleanup

Removing krout networking components also removes what depends on them:

- `krout service rm` removes the routes that use the service.
- `krout endpoint rm` removes the routes pinned to the endpoint. Routes that follow the service's active endpoint stay.
- `krout namespace rm` deletes the namespace's file, and with it every service and route in the namespace.

Each command prints what it removed. Choices made with `krout service use` are forgotten along with the service,
endpoint or namespace they applied to.

To delete everything in a namespace you can run `krout namespace rm`.

### The daemon

- `krout daemon run` stays in the foreground. Use it from a service manager such as systemd, as shown under
  [Running with systemd](#running-with-systemd).
- `krout daemon start` runs the same thing in the background, returns once it is serving, and logs to
  `~/.local/state/krout/daemon.log`. It does not come back after a reboot.
- `krout daemon stop` stops whichever of the two is running.

The proxy listens on `127.0.0.1:80` by default on Linux and on `0.0.0.0:80` on macOS. `--http` changes the address and
can be repeated to listen on several, for example `--http 127.0.0.1:80 --http 100.64.0.5:80`, or `--http 0.0.0.0:80` for
all of them.

The log has the daemon's own events and failed upstream requests. Pass `--access-log` (or set `KROUT_ACCESS_LOG=true`)
to add a line for every proxied request.

### Running with systemd

On linux you can start and manage the daemon using systemd. To do so add a user systemd unit at
`~/.config/systemd/user/krout.service` containing:

```ini
[Unit]
Description=krout daemon

[Service]
ExecStart=%h/.local/bin/krout daemon run
Restart=always
RestartSec=5

[Install]
WantedBy=default.target
```

`ExecStart` needs the full path of the binary (`%h` is your home directory), and is where flags such as `--http` go.
Stop a daemon that is already running, then enable the unit:

```sh
systemctl --user daemon-reload
systemctl --user enable --now krout
```

### Status and JSON

`krout status` reports configuration problems, whether the daemon is running and whether the docker agent is connected.
With `--json` it also carries the addresses the agent serves on, which is what a tool needs to point containers at it:

```sh
krout status --json | jq -r .agent.dns     # 172.17.0.1:53
```

The `list` commands take `--json` as well. A running daemon also serves its live routes at `http://krout.test`.

### Shell completions

`krout completions <shell>` prints a completion script for commands and flags. For fish:

```sh
krout completions fish > ~/.config/fish/completions/krout.fish
```

For bash, add `source <(krout completions bash)` to `~/.bashrc`. For zsh, write the script to a file named `_krout` in a
directory on your `fpath`.

## Docker

Containers cannot use the host's loopback, so a small agent gives them a DNS server and a way to reach the proxy. It
runs as a host-network container bound to the gateway address of docker's default bridge (usually `172.17.0.1`), which
every container can reach whatever network it is on. Containers do not need to join a network.

```sh
krout docker enable
```

This runs the published agent image, `ghcr.io/kepler16/krout`, at the tag matching the version of the `krout` binary, so
the two always speak the same protocol. Use `--image` (or `KROUT_AGENT_IMAGE`) to run a different one. A binary built
from source reports the version `dev`, for which no image is published, so it needs a local build:

```sh
docker build -t krout .
krout docker enable --image krout
```

The agent:

- answers `*.test` with its own address and forwards every other name upstream,
- relays HTTP on port 80 to the daemon,
- opens connections to containers for `container://` and `container+h2c://` endpoints.

The agent opens every connection between the two, to the daemon's tunnel address (`127.0.0.1:7980`): one it keeps open
to take requests from the daemon, and one more for each client it relays and each connection to a container. It
reconnects when the daemon restarts. After upgrading `krout`, run `krout docker enable` again so that the agent matches
the daemon.

Containers then need to send their DNS queries to the agent. Choose one:

- **Per container**: `docker run --dns 172.17.0.1 ...`, or in compose:

  ```yaml
  services:
    app:
      dns: [172.17.0.1]
  ```

- **For every container**: set it in docker's daemon configuration (`/etc/docker/daemon.json`, or the engine settings of
  Docker Desktop) and restart docker:

  ```json
  { "dns": ["172.17.0.1"] }
  ```

  Every container then depends on the agent for all of its lookups, so they fail while the agent is not running.

Names of other containers on the same network keep resolving either way.

### Upstream DNS

The agent forwards names outside `.test` to an upstream resolver:

- On Linux, `krout docker enable` passes it the nameservers from the host's `/etc/resolv.conf`. The agent shares the
  host's network, so it resolves exactly what the host does, including VPN and internal names.
- Elsewhere the agent reads the `/etc/resolv.conf` docker gives its container. That file lists only the agent once
  docker's daemon configuration points at it, so pass the resolver explicitly:
  `krout docker enable --upstream 10.0.0.1`.

`--upstream` overrides either default and can be repeated.

### Container addresses

A container endpoint is resolved to the container's address with `docker inspect` when krout opens a connection to it.
The address is cached:

| Age of the address | What a new connection does                   |
| ------------------ | -------------------------------------------- |
| Under 10 seconds   | Uses it.                                     |
| 10 to 15 seconds   | Uses it, and refreshes it in the background. |
| Over 15 seconds    | Waits for a fresh lookup.                    |

Under steady traffic no request waits for a lookup. A failed connection drops the cached address straight away. After a
container is recreated, requests can reach its old address for up to 15 seconds.

---

## Development

```
just build      # release binary in target/release
just test       # every test
just lint       # formatting and clippy
just fmt
just install    # copy the release binary to ~/.local/bin
```

The source is organised by what each part does:

| Directory                            | Contents                                                          |
| ------------------------------------ | ----------------------------------------------------------------- |
| `src/cli`                            | Arguments and one module per command. Nothing else uses clap.     |
| `src/config`                         | Namespace files and the state file: reading, validating, editing. |
| `src/router`                         | Turning the configuration into a route table.                     |
| `src/proxy`, `src/dns`, `src/tunnel` | The three servers.                                                |
| `src/daemon`                         | Wiring the servers together, reloading, starting and stopping.    |
| `src/docker`                         | The agent, its container, and container address lookup.           |

Tests live in `tests/` and use krout from the outside: `cli.rs` and `daemon.rs` run the binary, the others use the
library's public API over real sockets. None of them needs docker.

### Releases

A release is identified by its commit as `yyyy.mm.dd.commit-count`: the date of the commit in UTC and the number of
commits it contains, for example `2026.12.13.142`. `just version` prints it.

```sh
just release            # release the commit master points to
just release <revision> # release another commit that is on master
```

This starts the release workflow on GitHub for that commit, which runs the tests, builds the binaries for Linux and
macOS, publishes the agent image as `ghcr.io/kepler16/krout:<version>` and `:latest`, and creates the tag and a GitHub
release with the binaries. The Linux binaries are statically linked.

## Status

Developed and tested on Linux with Docker Engine. The macOS path (agent reaching the daemon through
`host.docker.internal`) is implemented but has not been run yet. Only HTTP is served; HTTPS with a local certificate
authority is not implemented.
