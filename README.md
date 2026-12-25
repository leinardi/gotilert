# Gotilert

**Gotify-compatible** gateway that forwards notifications to **Prometheus Alertmanager**. Use it
when a tool supports Gotify (but not Alertmanager) and you still want a single alerting pipeline.

## 💡 What is "Gotilert"?

Gotilert exposes a small subset of Gotify's app API (mainly `POST /message`), authenticates the
request with an **app token**, then turns the message into a **firing Alertmanager alert** (via
`/api/v2/alerts`).

It's intentionally small: no users, no Web UI, no message history, just a bridge.

## ⬆️ Upgrading from 1.x

2.0 is a rewrite in Rust and a breaking release: the command line, the configuration keys, the
error bodies, the log format and the container image's defaults changed. The alert labels and
annotations did not. See [Migrating from 1.x to 2.0](docs/migration.md) before you upgrade.

## 🪶 Resource usage

Gotilert is designed to be lightweight: a single static binary in a distroless image, with a small
memory footprint when idle. Exact usage depends on the platform and the container runtime.

## 📦 What Gotilert Does

- Implements a **Gotify-ish** API:
  - `POST /message` (JSON + form)
  - Token auth via, in this order of precedence:
    1. `X-Gotify-Key: <token>`
    2. `?token=<token>`
    3. `Authorization: Bearer <token>`
- Forwards to Alertmanager:
  - `POST <alertmanager.url>/api/v2/alerts` (a path prefix in the URL is kept)
  - Optional **Basic Auth** or **Bearer token**, inline or read from a file
  - Optional `tls_config.ca_file` (a private CA) and `tls_config.insecure_skip_verify` (homelab
    self-signed setups)
  - **Bounded retries**: up to 3 attempts with a short backoff, for transient errors (timeouts,
    connection errors) and upstream `429`/`5xx`, all within `alertmanager.timeout`
- Mapping:
  - Gotify `priority` → alert `severity` via `defaults.severity_from_priority` (required)
  - TTL controls `startsAt`/`endsAt` (`defaults.ttl`, required, must be more than 0)
  - Gotify well-known `extras` → Alertmanager **annotations**:
    - `client::display.contentType` → `gotify_content_type`
    - `client::notification.click.url` → `gotify_click_url`
    - `client::notification.bigImageUrl` → `gotify_big_image_url`
    - `android::action.onReceive.intentUrl` → `gotify_on_receive_intent_url`
- Routing flexibility:
  - One `apps` entry per token: `name`, labels, severity mapping
  - `alertname` can be set globally (`defaults`) and per app
- Alert identity (Gotify-like behavior):
  - Alertmanager deduplicates alerts by their **labels**
  - Gotilert includes a unique `gotilert_id` **label** per incoming message so every
    `POST /message` becomes a distinct alert

## 🔌 Endpoints

- `GET /healthz` → `200 ok`
- `GET /readyz` → `200 ok` when Alertmanager's `/-/ready` answers `200` within 2s, `503` with
  the reason as plain text otherwise
- `GET /metrics` → Prometheus metrics, in the OpenMetrics text format
- `POST /message` → Gotify-ish JSON response (and forwards to Alertmanager)

The probes and `/metrics` also answer `HEAD`. Every error but the `503` of `/readyz` is a JSON
body in Gotify's shape:

```json
{"error":"Forbidden","errorCode":403,"errorDescription":"missing or invalid token"}
```

## 🚀 Quick Start

### 1) Create a config file

A complete example is in [`examples/gotilert.yaml`](examples/gotilert.yaml). Replace the tokens
and the Alertmanager URL with your own.

### 2) Run locally (binary)

```bash
./gotilert --config examples/gotilert.yaml
```

Without `--config`, Gotilert reads `/etc/gotilert/config.yaml`.

### 3) Run with Docker (single host)

The image reads `/etc/gotilert/config.yaml`, so mounting the file there is all it needs:

```bash
docker run --rm \
  -p 8008:8008 \
  -v "$(pwd)/examples/gotilert.yaml:/etc/gotilert/config.yaml:ro" \
  ghcr.io/leinardi/gotilert:latest
```

The image runs as `65532:65532` and has a `HEALTHCHECK` that runs `gotilert --healthcheck`,
which probes `/healthz` on `server.listen_address` from the same configuration. If you mount the
configuration somewhere else, pass the same `--config` to the server and to the health check
(the Compose file below shows how).

### 4) Docker Compose example

See [`deployments/docker/docker-compose.yaml`](deployments/docker/docker-compose.yaml).

## 📨 Send a notification (Gotify-compatible)

### JSON

```bash
curl -sS -X POST \
  -H 'X-Gotify-Key: TOKEN_FOR_TRUENAS' \
  -H 'Content-Type: application/json' \
  -d '{"message":"Disk warning","title":"truenas","priority":7}' \
  http://localhost:8008/message
```

### Form

```bash
curl -sS -X POST \
  -H 'Authorization: Bearer TOKEN_FOR_TRUENAS' \
  -H 'Content-Type: application/x-www-form-urlencoded' \
  --data 'message=Hello&title=test&priority=5' \
  http://localhost:8008/message
```

A body without a `Content-Type` is read as a form.

Validation rules:

- `message` is **required**
- `priority` defaults to `5` if missing and must be a whole number `>= 0`
- `title` is optional
- JSON field names are case-sensitive and each value must have its field's type
- the token is checked first: a missing or unknown token is a `403` before the body is read
- the body must be at most 1 MiB (`413`) and arrive within 10s (`408`)

A forward that fails after its retries is answered `502`.

## ⚙️ Configuration

Gotilert reads a YAML file, by default `/etc/gotilert/config.yaml`:

```bash
gotilert --config /path/to/gotilert.yaml
```

A missing default file counts as an empty configuration (which then fails validation for its
required keys); a missing file given with `--config` is an error. Unknown keys are refused, and
every problem is logged with its key and where it came from, never its value.

### Example

See [`examples/gotilert.yaml`](examples/gotilert.yaml).

### Keys

| Key | Default | Meaning |
| --- | --- | --- |
| `server.listen_address` | `:8008` | `:port` (every interface), `127.0.0.1:port` or `[::1]:port`; no host names |
| `server.shutdown_timeout` | `10s` | How long a shutdown waits for open requests |
| `log.format` | `text` | `text` or `json` |
| `log.level` | `info` | `debug`, `info`, `warn` or `error` |
| `alertmanager.url` | required | `http` or `https` base URL; no credentials, query or fragment |
| `alertmanager.timeout` | `5s` | The whole forward of one message, retries and backoff included |
| `alertmanager.attempt_timeout` | `min(2s, timeout)` | One HTTP attempt; at most `timeout` |
| `alertmanager.basic_auth.username` |  | Basic auth user name |
| `alertmanager.basic_auth.password` / `password_file` |  | Basic auth password, inline or from a file |
| `alertmanager.bearer_token` / `bearer_token_file` |  | Bearer token, inline or from a file; exclusive with `basic_auth` |
| `alertmanager.tls_config.ca_file` |  | PEM bundle trusted besides the system's roots |
| `alertmanager.tls_config.insecure_skip_verify` | `false` | Accept any certificate |
| `defaults.alertname` | `GotilertNotification` | The alert name of an app without its own |
| `defaults.ttl` | required | How long an alert fires; more than 0 |
| `defaults.labels` |  | Labels on every alert |
| `defaults.severity_from_priority` | required | List of `{priority, severity}` |
| `apps` |  | List of apps: `name`, `token` or `token_file`, `alertname`, `labels`, `severity_from_priority` |

Durations are written like `500ms`, `10s`, `5m` or `1h30m`. Severities are `info`, `warning`
(or `warn`) and `critical` (or `crit`). Label names follow Prometheus's syntax and label values
are text: quote a value that YAML would read as a number or a boolean. Write a number in the
file without a leading zero: `010` is octal, and `08` is text, which a number key refuses and a label
takes as written. In the file, `true`, `True` and `TRUE`, and the same of `false`, are booleans; an
environment variable takes only `true` or `false`.

### Secrets

App tokens and Alertmanager credentials are secrets. Each can be written inline (`token`,
`password`, `bearer_token`) or read from a file (`token_file`, `password_file`,
`bearer_token_file`), such as a Docker or Kubernetes secret; a file is read once at startup and
trimmed. Set one of the two, not both. Every app needs its own token. Alertmanager credentials
with an `http` URL cross the network in clear text: gotilert starts, with a warning, but use
`https` unless the network path is trusted.

### Environment variables

Every scalar key and `defaults.labels` can also be set with a `GOTILERT_` variable, `__`
separating the levels; a variable overrides the file:

```bash
GOTILERT_ALERTMANAGER__URL=http://alertmanager:9093
GOTILERT_ALERTMANAGER__BASIC_AUTH__PASSWORD_FILE=/run/secrets/alertmanager-password
GOTILERT_DEFAULTS__LABELS__environment=prod
```

The `apps` and `severity_from_priority` lists come from the file only. A `GOTILERT_` variable
that names no key is refused; one without `__` is ignored with a warning.

### TTL (required)

`defaults.ttl` must be **more than 0**. It controls:

- `startsAt` = the time the message arrived
- `endsAt` = `startsAt` + `defaults.ttl`

Typical values:

- `15m` / `1h` for "notification-style" messages
- longer TTLs keep alerts firing longer (and can affect repeat notifications in Alertmanager)

### Mapping rules

Severity mapping precedence:

1. the app's `severity_from_priority` (if present and not empty), which replaces the defaults' list
2. `defaults.severity_from_priority` (always required)

An exact priority wins; otherwise the closest lower one; below the lowest entry, the lowest entry.

Labels are merged in this order, later winning:

1. `defaults.labels`
2. the app's `labels`
3. computed labels: `alertname`, `app` (the app's `name`), `severity`, `priority` and
   `gotilert_id`

Annotations: `summary` (the title, else the message cut at 120 characters, else the app name),
`description` (the message) and the mapped `extras` above.

Alert name precedence:

1. the app's `alertname` (if set)
2. `defaults.alertname`
3. `GotilertNotification` (fallback)

## 🔔 Alertmanager routing tips (important)

Alertmanager notification delivery depends on `route.group_by` and timers. If you want Gotilert to
behave closer to Gotify (**one notification per message**), group Gotilert alerts by `gotilert_id`.

Example:

```yaml
route:
  receiver: ops-default
  group_by: [ 'environment', 'alertname', 'instance' ]
  group_wait: 10s
  group_interval: 2m
  repeat_interval: 4h
  routes:
    - receiver: ops-default
      matchers:
        - source="gotilert"
      group_by: [ 'gotilert_id' ]
      group_wait: 0s
      group_interval: 10s
      repeat_interval: 24h
```

Tip: set `defaults.labels.environment` (e.g. `prod`) so alert grouping never mixes environments.

## ✅ Health & Readiness

- `/healthz` is a basic liveness endpoint. `gotilert --healthcheck` probes it and exits `0` when
  it answers `200`, `1` otherwise; the container image uses it as its `HEALTHCHECK`.
- `/readyz` reflects "can forward": it probes Alertmanager's `/-/ready` under the configured base
  URL.

Exit codes: `0` after a clean shutdown (SIGINT or SIGTERM), `1` for a configuration or runtime
error, `2` for a refused command line.

## 🔐 Security Notes

- Treat app tokens as **secrets** (don't print them, don't commit them); prefer the `*_file` keys.
- Gotilert is best run on an **internal network** (it's an ingress point for alerts).
- If you expose it externally, put it behind a reverse proxy and apply:
  - TLS
  - IP allowlists / auth
  - rate limiting

## 🤝 Contributing

PRs and issues are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md). Report vulnerabilities
privately, as described in [SECURITY.md](SECURITY.md). How a release is cut, and how to verify one,
is in [docs/internal/release.md](docs/internal/release.md).
