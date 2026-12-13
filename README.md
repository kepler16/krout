# krout

A reverse proxy and DNS server for stable local `.test` domains. Routes map hosts and paths to services, and a service
can be switched between several endpoints (a process on the host, a container, a remote environment) without touching
the routes.

One native binary does the work. Docker is only needed when containers must reach the routes or when a route points at a
container.

## Concepts

- **Endpoint**: a URL that can serve requests.
- **Service**: a named set of endpoints, one of which is active.
- **Route**: a host and optional path prefix that sends requests to a service's active endpoint. A route may pin a
  specific endpoint instead.
- **Namespace**: one file in `conf.d`. Names only need to be unique within a namespace, and a route refers to services
  in its own namespace.

## Quick start

```sh
krout service add api --endpoint host=http://localhost:3000 \
                      --endpoint staging=https://api.staging.example.com
krout route add api.test --service api
krout daemon start

curl http://api.test/            # served by localhost:3000
krout service use api staging    # switch, takes effect immediately
krout service reset api          # back to the default endpoint
```

The daemon needs two things from the system, described under [Host setup](#host-setup): `.test` names must resolve
through its DNS server, and it must be able to bind port 80.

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

Endpoint schemes:

| Scheme                       | Meaning                                                   |
| ---------------------------- | --------------------------------------------------------- |
| `http://`, `https://`        | Dialled from the host. HTTPS uses the system trust store. |
| `h2c://`                     | HTTP/2 without TLS, for gRPC services.                    |
| `container://name:port`      | HTTP to a container, reached through the docker agent.    |
| `container+http://name:port` | The same, spelled out.                                    |
| `container+h2c://name:port`  | HTTP/2 without TLS to a container, for gRPC.              |

A container is named by its container name or ID. A compose service called `api` in project `shop` is the container
`shop-api-1`.

Requests keep their original `Host` header. Set `preserve_host = false` on an endpoint (or pass `--rewrite-host` to
`krout endpoint add`) to send the endpoint's own host instead, which remote services behind a virtual-host load balancer
usually need. `X-Forwarded-For`, `X-Forwarded-Host` and `X-Forwarded-Proto` are always set.

Matching rules:

- An exact host beats a wildcard, and a longer wildcard suffix beats a shorter one.
- `*.api.test` matches any depth of subdomain but not `api.test` itself.
- Within a host the longest matching path prefix wins. Prefixes match whole segments, so `/v1` matches `/v1/users` but
  not `/v10`.
- The path is passed to the endpoint unchanged.

`krout service use` records its choice in `~/.local/state/krout/state.toml`, so switching never rewrites a declarative
file.

Both directories can be moved with `--config-dir` and `--state-dir`, or with `KROUT_CONFIG_DIR` and `KROUT_STATE_DIR`.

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

`--http` can be repeated to listen on several addresses, for example `--http 127.0.0.1:80 --http 100.64.0.5:80`, or
`--http 0.0.0.0:80` for all of them.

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

## Host setup

krout does not change system configuration. These steps are yours to apply.

### DNS

The daemon answers every name under `.test` on `127.0.0.1:5343` by default.

With systemd-resolved, add this to `/etc/systemd/resolved.conf` and restart the service:

```ini
[Resolve]
DNS=127.0.0.1:5343
Domains=~test
```

On macOS, create `/etc/resolver/test`:

```
nameserver 127.0.0.1
port 5343
```

### Port 80

On Linux an unprivileged process can bind port 80 when `net.ipv4.ip_unprivileged_port_start` is 80 or lower. Otherwise
grant the binary the capability with `sudo setcap cap_net_bind_service=+ep "$(command -v krout)"`, or pick another
address with `--http`.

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
