# Connecting Local MCP Clients to Voxelle

Voxelle exposes a strictly scoped, local-only [Model Context Protocol (MCP)](https://modelcontextprotocol.io/) server for your dictations and Word Coach vocabulary.

## Exposed Tools

| Tool | Access | Description |
|---|---|---|
| `search_transcripts` | Read | Search saved transcripts (`raw_transcript` and `edited_text`) by keyword |
| `get_transcript` | Read | Retrieve a single transcript entry by ID |
| `search_vocabulary` | Read | Search saved Word Coach entries |
| `get_word_details` | Read | Fetch definition, register, example, and status for one word |
| `save_vocabulary_word` | Write | Save a word into Word Coach (requires `Allow vocabulary writes via MCP` enabled in Assistant & MCP; denied by default) |
| `get_speech_coach_summary` | Read | Return deterministic filler-word, vague-phrase, and diversity stats |

Audio recording, screen capture, shell execution, and arbitrary filesystem reads are **never** exposed over MCP.

---

## Option 1: stdio Transport (Recommended)

`stdio` launches Voxelle as a subprocess without opening any network port. It works even when the Voxelle desktop window is already open.

### Claude Desktop / Cursor / VS Code JSON Config

```json
{
  "mcpServers": {
    "voxelle": {
      "command": "C:\\Path\\To\\voxelle.exe",
      "args": ["--mcp"]
    }
  }
}
```

Notes:
- To allow `save_vocabulary_word` via stdio, enable **Allow vocabulary writes via MCP** in the **Assistant & MCP** view or pass `"args": ["--mcp", "--mcp-allow-writes"]`.
- By default, Voxelle reads the SQLite database at `%APPDATA%\com.voxelle.app\voxelle.db` (`VOXELLE_DATA_DIR` overrides the folder if needed).

---

## Option 2: Loopback HTTP Transport (Optional)

1. Open **Assistant & MCP** in Voxelle.
2. Turn on **Loopback HTTP server** (binds strictly to `127.0.0.1`, default port `3847`).
3. Copy the per-install **Bearer token** (stored locally in `kv_meta`).

Every HTTP request must:
- Target `POST http://127.0.0.1:3847/mcp` (or `/`)
- Send a loopback `Host` header (`127.0.0.1:<port>` or `localhost:<port>`) — other hosts are rejected (`403 Forbidden`) to block DNS rebinding
- Send either no `Origin` header or a loopback `http://127.0.0.1` / `http://localhost` origin (wildcard CORS is never enabled)
- Include `Authorization: Bearer <token>` (`401 Unauthorized` otherwise)
- Stay within the limits: body up to 64 KB (`413`), each header line up to 8 KB, at most 64
  headers (`431`), and the whole request answered within 15 seconds (slower connections are closed)

### Quick Check (`curl`)

```bash
curl -X POST http://127.0.0.1:3847/mcp \
  -H "Authorization: Bearer YOUR_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
```
