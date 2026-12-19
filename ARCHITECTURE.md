# OpenStage architecture (draft)

- Host (UI + doc model + command registry: FNV-1a-64 open-addressed hash table name->handler).
- Embedded Web GUI (`ui/` HTML/CSS/JS compiled in via `include_str!` in `src/ui.rs`) is served by
  the loopback HTTP server (`src/http_server.rs`); it reads the GET state feed and drives the
  host through `POST /api/v1/actions/*` (`src/actions.rs`) over one mutex-protected `ServerState`.
- Task worker process per source family; shared-memory queue transport; state changes by message.
- Audio subsystem with closed-loop latency governor (target fixed_latency_ms, audio-delay add).
- Output pipeline = destination + encoder preset + audio map + optional caption transcription.
- Outbound HTTP(S) client (`src/outbound.rs`, `ureq` + `rustls` with the ring provider and
  `webpki-roots` public roots plus optional extra CA PEM from `OCSTAGE_TLS_CA_FILE`) is shared by
  the multistream controller transport (`src/multistream.rs`: `set_base_url`, remote
  create/add/start/stop/delete; `http://` and `https://`, no redirects, 5 s total timeout,
  10 MiB response cap) and outbound webhook delivery (`src/webhook.rs`:
  `POST /api/v1/webhooks/test`, `GET /api/v1/webhooks`; 10 s timeout, 32 KiB request envelope,
  64 KiB response cap, redirects not followed, stateless).
- No the original vendor assets, names, endpoints or licence cryptography.
