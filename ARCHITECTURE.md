# OpenStage architecture (draft)

- Host (UI + doc model + command registry: FNV-1a-64 open-addressed hash table name->handler).
- Task worker process per source family; shared-memory queue transport; state changes by message.
- Audio subsystem with closed-loop latency governor (target fixed_latency_ms, audio-delay add).
- Output pipeline = destination + encoder preset + audio map + optional caption transcription.
- No Telestream assets, names, endpoints or licence cryptography.
