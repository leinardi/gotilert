# Migrating from 1.x to 2.0

gotilert 2.0 is a rewrite of the 1.x Go gateway in Rust, released as a breaking major. The Gotify
API (`POST /message` and its token sources) and the alerts it sends (labels, annotations,
`gotilert_id`) are unchanged, so Alertmanager routes and clients keep working. What changes is how
you start it, the configuration file, a few HTTP answers, the logs, the metrics format and the
container image's defaults.

To upgrade:

1. Rewrite the configuration file (see [Configuration](#configuration) and the
   [before and after example](#before-and-after)).
2. Replace the command-line flags (see [Command line](#command-line)).
3. In Docker, mount the file at `/etc/gotilert/config.yaml` and drop the `command` (see
   [Container image](#container-image)).
4. Update anything that parses gotilert's logs or error bodies (see [Logging](#logging) and
   [Requests and responses](#requests-and-responses)).

2.0 refuses a 1.x configuration file outright rather than reading part of it, so a missed step
shows up at startup, not later.

## Command line

| 1.x | 2.0 |
| --- | --- |
| `--config.file=<path>` | `--config <path>` or `--config=<path>` |
| no `--config.file`: logs a line and exits 0 without starting | no `--config`: reads `/etc/gotilert/config.yaml` |
| `--log-format`, `--log-level` | removed: `log.format` and `log.level` in the file, or `GOTILERT_LOG__FORMAT` and `GOTILERT_LOG__LEVEL` |
| `--log-time` | removed: every log line has its time |
| `--version` | removed: the version is logged at startup and exported as `gotilert_build_info` |
|  | `--healthcheck` (new): probes the running gateway's `/healthz` |

- Flags take two dashes. Go accepted `-config.file` and `-log-level`; 2.0 refuses any single-dash
  flag longer than one letter (`-h` is the only short flag).
- A 1.x flag is refused with what replaces it, for example
  `error: '--config.file' was renamed: use '--config <path>'`.
- A missing default file counts as an empty configuration, which then fails validation for its
  required keys. A missing file given with `--config` is an error.

Exit codes:

| Situation | 1.x | 2.0 |
| --- | --- | --- |
| Clean shutdown (SIGINT or SIGTERM) | 0 | 0 |
| Shutdown that had to cut open connections after `server.shutdown_timeout` | 1 | 0, logged at warn |
| No configuration given | 0, without starting | reads the default path; exit 1 if it is missing or invalid |
| Invalid configuration or startup error | 1 | 1 |
| Invalid command line | 1 | 2 |

## Configuration

### Renamed and removed keys

Keys are snake_case, and the `logging` section is now `log`.

| 1.x | 2.0 |
| --- | --- |
| `server.listenAddr` | `server.listen_address` |
| `server.readTimeout`, `server.writeTimeout`, `server.idleTimeout` | removed: fixed timeouts (5s to send a request's head, 10s to send a message body, 15s for a write that makes no progress) |
| `server.shutdownTimeout` | `server.shutdown_timeout` |
| `logging.format` | `log.format`: `text` or `json` (`plain` is gone) |
| `logging.level` | `log.level` |
| `logging.includeTime` | removed |
| `alertmanager.basicAuth` | `alertmanager.basic_auth` |
| `alertmanager.bearerToken` | `alertmanager.bearer_token` |
| `alertmanager.tlsConfig.insecureSkipVerify` | `alertmanager.tls_config.insecure_skip_verify` |
| `defaults.severityFromPriority` (map) | `defaults.severity_from_priority` (list) |
| `apps` (map keyed by token) | `apps` (list) |
| `apps.<token>.appName` | `apps[].name`, with the token in `apps[].token` |
| `apps.<token>.severityFromPriority` | `apps[].severity_from_priority` |

New keys:

- `alertmanager.attempt_timeout`: the timeout of one HTTP attempt (see
  [To Alertmanager](#to-alertmanager)).
- `alertmanager.basic_auth.password_file`, `alertmanager.bearer_token_file` and
  `apps[].token_file`: read a secret from a file (see [Secrets in files](#secrets-in-files)).
- `alertmanager.tls_config.ca_file`: a PEM bundle trusted besides the system's roots.

### Apps

`apps` was a map from token to app; it is a list of apps, each with its `name` and either a
`token` or a `token_file`:

```yaml
# 1.x
apps:
  "TOKEN_FOR_TRUENAS":
    appName: "truenas"
    labels:
      service: "nas"

# 2.0
apps:
  - name: truenas
    token: TOKEN_FOR_TRUENAS
    labels:
      service: nas
```

A token may not be blank or start or end with white space, and two apps may not share one.

### Severity mapping

`severityFromPriority` was a map from priority to severity; `severity_from_priority` is a list of
`{priority, severity}` entries. The lookup is unchanged: an exact priority wins, otherwise the
closest lower one, and below the lowest entry, the lowest entry. A priority listed twice is
refused.

```yaml
# 1.x
severityFromPriority:
  0: info
  5: warning
  10: critical

# 2.0
severity_from_priority:
  - { priority: 0, severity: info }
  - { priority: 5, severity: warning }
  - { priority: 10, severity: critical }
```

### Before and after

The 1.x example configuration, without its comments, and the same settings in 2.0. The annotated
2.0 version is [`examples/gotilert.yaml`](../examples/gotilert.yaml).

1.x:

```yaml
server:
  listenAddr: "0.0.0.0:8008"
  readTimeout: "5s"
  writeTimeout: "10s"
  idleTimeout: "60s"
  shutdownTimeout: "10s"

logging:
  format: plain
  level: info
  includeTime: false

alertmanager:
  url: "http://localhost:9093"
  timeout: "5s"
  tlsConfig:
    insecureSkipVerify: true
  basicAuth:
    username: "alertuser"
    password: "alertpass"

defaults:
  alertname: "GotilertNotification"
  ttl: "5m"
  labels:
    source: "gotilert"
    environment: "dev"
  severityFromPriority:
    0: info
    5: warning
    10: critical

apps:
  "TOKEN_FOR_TRUENAS":
    appName: "truenas"
    labels:
      service: "nas"
      team: "ops"

  "TOKEN_FOR_BACKUP":
    appName: "backup"
    alertname: "BackupJobAlert"
    labels:
      service: "backup"
      team: "platform"
    severityFromPriority:
      0: info
      1: warning
      3: critical

  "TOKEN_FOR_MISC":
    appName: "misc"
    labels:
      service: "misc"
      team: "platform"
      severity_hint: "notify-only"
    severityFromPriority:
      0: info
```

2.0:

```yaml
server:
  listen_address: "0.0.0.0:8008"
  shutdown_timeout: 10s

log:
  format: text
  level: info

alertmanager:
  url: http://localhost:9093
  timeout: 5s
  tls_config:
    insecure_skip_verify: true
  basic_auth:
    username: alertuser
    # Or password: alertpass, inline.
    password_file: /run/secrets/alertmanager-password

defaults:
  alertname: GotilertNotification
  ttl: 5m
  labels:
    source: gotilert
    environment: dev
  severity_from_priority:
    - { priority: 0, severity: info }
    - { priority: 5, severity: warning }
    - { priority: 10, severity: critical }

apps:
  - name: truenas
    token: TOKEN_FOR_TRUENAS
    labels:
      service: nas
      team: ops

  - name: backup
    token: TOKEN_FOR_BACKUP
    alertname: BackupJobAlert
    labels:
      service: backup
      team: platform
    severity_from_priority:
      - { priority: 0, severity: info }
      - { priority: 1, severity: warning }
      - { priority: 3, severity: critical }

  - name: misc
    token: TOKEN_FOR_MISC
    labels:
      service: misc
      team: platform
      severity_hint: notify-only
    severity_from_priority:
      - { priority: 0, severity: info }
```

`listen_address: ":8008"` (the 2.0 default) listens on every interface, IPv4 and IPv6.

### Stricter validation

1.x ignored what it did not know and stopped at the first problem. 2.0 checks the whole file and
reports every problem before it exits with code 1.

- **Unknown keys are refused**, so a misspelled key or a 1.x camelCase name is an error, not a
  setting silently left at its default. A key written without a value is refused too.
- **Durations** are written like `500ms`, `10s`, `5m` or `1h30m`, and every duration must be more
  than zero. In 1.x, `0` meant "the built-in default" for the server timeouts and "no overall
  limit" for `alertmanager.timeout`; in 2.0, leave the key out to get its default.
- **`server.listen_address`** takes an IP address or no host at all (`:8008`), and a port from 1 to
  65535. A host name such as `localhost:8008` is refused, since the address is bound, not
  resolved. Left unset it is `:8008`; 1.x used Go's default, port 80.
- **`alertmanager.url`** may not carry credentials (`https://user:pass@host`), a query or a
  fragment: put credentials in `basic_auth` or `bearer_token`.
- **Inline secrets** (`token`, `password`, `bearer_token`) may not start or end with white space.
  1.x trimmed the user name, the password and the bearer token when it sent them; 2.0 sends them as
  written.
- **Labels**: a label name must match Prometheus's syntax, `[a-zA-Z_][a-zA-Z0-9_]*`, and a label
  value must be text. Quote a value YAML would read as a number or a boolean (`rack: "12"`).
- **`log.format` and `log.level`** take only the lower-case values `text` and `json`, and
  `debug`, `info`, `warn` and `error`. `plain`, `warning`, `fatal`, `panic` and upper-case
  spellings are refused.
- Severities are read as before: `info`, `warning` or `warn`, `critical` or `crit`, in any case.

Each problem is logged as one `invalid configuration` error with the key (`apps[1].token`), where
the value came from (`file:line:column`, an environment variable's name or a secret file's path)
and the rule it broke. The value itself is never logged, since it may be a token written under the
wrong key; 1.x quoted some values in its errors. A YAML syntax error is reported with its location
only.

### Environment variables

New in 2.0: every key except the two lists can be set with a `GOTILERT_` variable, `__` separating
the levels. A variable overrides the file.

```bash
GOTILERT_ALERTMANAGER__URL=http://alertmanager:9093
GOTILERT_LOG__FORMAT=json
GOTILERT_DEFAULTS__LABELS__environment=prod
```

- `apps` and `severity_from_priority` come from the file only; a `GOTILERT_APPS__...` variable is
  refused.
- A `GOTILERT_` variable with `__` that names no key is refused.
- A `GOTILERT_` variable without `__` is not configuration: it is ignored, with a warning.

### Secrets in files

`token_file`, `alertmanager.basic_auth.password_file` and `alertmanager.bearer_token_file` read
the secret from a file, such as a Docker or Kubernetes secret, once at startup. The content is
trimmed and may not be empty. Set either the inline key or its `_file`, not both.

## Requests and responses

### From Gotify clients

The endpoints, the token sources and their precedence (`X-Gotify-Key`, then `?token=`, then
`Authorization: Bearer`) and the success answer are unchanged.

**Error bodies** take Gotify's shape. 1.x answered `{"error":"missing or invalid token"}`; 2.0
answers:

```json
{"error":"Forbidden","errorCode":403,"errorDescription":"missing or invalid token"}
```

`error` is the status's reason phrase and `errorDescription` the reason. Anything that matched
1.x's `error` text should read `errorDescription`, or better, the status code.

Status codes:

| Case | 1.x | 2.0 |
| --- | --- | --- |
| Body over 1 MiB | 400 | 413 |
| Body not sent within 10s of the request's head | cut by `server.readTimeout` (5s by default), which covered the whole request | 408 |
| Unknown path | 404, plain text | 404, JSON |
| `/healthz`, `/readyz`, `/metrics` with a method other than `GET` or `HEAD` | answered | 405 with `Allow: GET, HEAD` |
| `/message` with a method other than `POST` | 405 | 405 with `Allow: POST` |

A 408 or 413 closes the connection.

**Message bodies**:

- A form is read from the body only. 1.x also read `message`, `title` and `priority` from the
  URL query; 2.0 ignores them there (the `token` query parameter still works).
- JSON field names are case-sensitive: `"Message"` is no longer the message. A field given twice
  is refused, and every field must have its type, as before (`priority` a whole number).
- The answer's `date` is still UTC, and is now the same instant as the alert's `startsAt`.
- A `summary` cut from a long message is 120 characters, not 120 bytes, so it never splits a
  character.

### To Alertmanager

- **The URL's path is kept.** With `url: https://example.com/alertmanager`, 2.0 posts to
  `https://example.com/alertmanager/api/v2/alerts` and probes
  `https://example.com/alertmanager/-/ready`. 1.x dropped the path and used
  `https://example.com/api/v2/alerts`.
- **Timeouts**: `alertmanager.timeout` still bounds the whole forward, retries and backoff
  included, and defaults to 5s; `0` is no longer valid. Each attempt is now bounded by
  `alertmanager.attempt_timeout` (default: the smaller of 2s and `timeout`), where 1.x gave
  every attempt the whole `timeout`. A forward still makes at most 3 attempts, with a backoff of
  200ms, then 400ms, and a retry starts only when the time left exceeds its backoff.
- **The client** speaks HTTP/1.1 only, ignores the `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY`
  variables, and follows no redirect: a 3xx answer is a failure. 1.x used Go's default transport,
  which did all three.
- **TLS** trusts the system's roots plus `tls_config.ca_file`. `insecure_skip_verify` still
  accepts any certificate, but the handshake's signatures are still checked. An `https` URL with
  no trusted certificate at all (no readable system store and no `ca_file`) refuses to start.
  There is no post-quantum key exchange.
- **Answers** are judged by their status alone: a 2xx is a success as soon as its headers arrive,
  and no body is read.

## Logging

- The formats are `text` (the default) and `json`. `plain`, 1.x's default, is gone, and the line
  layout and field names differ from 1.x's: update any log parser.
- Every line has a UTC timestamp; `includeTime` and `--log-time` are gone.
- Levels are `debug`, `info`, `warn` and `error`. Libraries' records below info are not logged,
  so `debug` shows gotilert's own.
- Startup logs `gotilert starting` (version, commit, build date, configuration path) and a
  `configuration` line with the effective settings, secrets left out.
- The request log keeps its fields: `method`, `path` (without the query), `status` and
  `duration`, the latter written like `1.2ms`.
- A failed forward is logged as `forward to Alertmanager failed` with `app`, `upstream`, and
  either `status` and `reason` or `error`. The `reason` is the standard phrase for the status
  code. Nothing Alertmanager sends is logged: 1.x logged up to 64 KiB of its error body
  (`upstream_body`), which can echo request headers.
- Configuration problems are logged one per line, without their values (see
  [Stricter validation](#stricter-validation)). When the `log` keys are themselves invalid, the
  problems are written as text to stderr.

## Metrics

- `/metrics` is served in the OpenMetrics text format
  (`application/openmetrics-text; version=1.0.0`, ending in `# EOF`) instead of the Prometheus
  text format. The sample names are unchanged; a counter's `# TYPE` and `# HELP` lines name the
  family without `_total`. Prometheus scrapes either format.
- The request metrics keep their bounded labels: `method` is a standard method or `OTHER`, and
  `path` is the route (`/message`, `/healthz`, `/readyz`, `/metrics`) or `unmatched`. Before
  1.0.4, `path` was the requested path itself.
- New: `gotilert_build_info{version,commit,date}`, always 1, and the `process_*` families.
- Unchanged: `gotilert_http_requests_total`, `gotilert_http_request_duration_seconds`,
  `gotilert_forwarded_alerts_total` and `gotilert_upstream_failures_total`.

## Container image

- **The configuration path.** The image reads `/etc/gotilert/config.yaml` with no flag. The 1.x
  Compose example mounted `/config/gotilert.yaml` and passed `--config.file` and the log flags as
  the `command`; those flags now exit 2, so drop the `command` and mount the file at the default
  path.
- **A health check.** The image's `HEALTHCHECK` runs `gotilert --healthcheck`, which reads
  `server.listen_address` from the same default configuration and the environment. If you mount
  the configuration elsewhere, pass the same `--config` to both.
- **The user** is `65532:65532`, the same uid as 1.x's distroless `nonroot`, now set by number.
- **The base image** is a static image from `dhi.io` instead of `gcr.io/distroless/static`; there
  is still no shell.

```yaml
# 1.x
services:
  gotilert:
    image: ghcr.io/leinardi/gotilert:1
    volumes:
      - ./gotilert.yaml:/config/gotilert.yaml:ro
    command:
      - --config.file=/config/gotilert.yaml
      - --log-level=info
      - --log-format=plain

# 2.0, default path
services:
  gotilert:
    image: ghcr.io/leinardi/gotilert:2
    volumes:
      - ./gotilert.yaml:/etc/gotilert/config.yaml:ro

# 2.0, another path
services:
  gotilert:
    image: ghcr.io/leinardi/gotilert:2
    volumes:
      - ./gotilert.yaml:/config/gotilert.yaml:ro
    command: ["--config", "/config/gotilert.yaml"]
    healthcheck:
      test: ["CMD", "/usr/local/bin/gotilert", "--healthcheck", "--config", "/config/gotilert.yaml"]
```

The full example is [`deployments/docker/docker-compose.yaml`](../deployments/docker/docker-compose.yaml).
