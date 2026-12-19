# OpenStage architecture (draft)

- Host (UI + doc model + command registry: FNV-1a-64 open-addressed hash table name->handler).
- Embedded Web GUI (`ui/` HTML/CSS/JS compiled in via `include_str!` in `src/ui.rs`) is served by
  the loopback HTTP server (`src/http_server.rs`); it reads the GET state feed and drives the
  host through `POST /api/v1/actions/*` (`src/actions.rs`) over one mutex-protected `ServerState`.
- Task worker process per source family; shared-memory queue transport; state changes by message.
- Audio subsystem with closed-loop latency governor (target fixed_latency_ms, audio-delay add).
- Output pipeline = destination + encoder preset + audio map + optional caption transcription.
- No the original vendor assets, names, endpoints or licence cryptography.
